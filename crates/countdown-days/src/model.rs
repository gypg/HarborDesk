use harbor_calendar_widget::{next_lunar_date, Date};

pub const MAX_EVENTS: usize = 128;
pub const MAX_TITLE_CHARS: usize = 120;

/// The eight original Lume presets; Custom plus seven recurring holidays.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Preset {
    #[default]
    Custom,
    NewYear,
    SpringFestival,
    LabourDay,
    DragonBoat,
    MidAutumn,
    NationalDay,
    Christmas,
}
impl Preset {
    pub const ALL: [Self; 8] = [
        Self::Custom,
        Self::NewYear,
        Self::SpringFestival,
        Self::LabourDay,
        Self::DragonBoat,
        Self::MidAutumn,
        Self::NationalDay,
        Self::Christmas,
    ];
    /// Native/UI order copied from Lume's public settings list.
    pub const UI_ALL: [Self; 8] = [
        Self::SpringFestival,
        Self::NewYear,
        Self::LabourDay,
        Self::DragonBoat,
        Self::MidAutumn,
        Self::NationalDay,
        Self::Christmas,
        Self::Custom,
    ];
    pub const fn key(self) -> &'static str {
        match self {
            Self::Custom => "custom",
            Self::NewYear => "newYear",
            Self::SpringFestival => "springFestival",
            Self::LabourDay => "labourDay",
            Self::DragonBoat => "dragonBoat",
            Self::MidAutumn => "midAutumn",
            Self::NationalDay => "nationalDay",
            Self::Christmas => "christmas",
        }
    }
    pub fn parse(value: &str) -> Result<Self, String> {
        Self::ALL
            .into_iter()
            .find(|p| p.key() == value)
            .ok_or_else(|| format!("不支持的倒数日预设：{value}"))
    }
    pub const fn title(self) -> &'static str {
        match self {
            Self::Custom => "自定义",
            Self::NewYear => "元旦",
            Self::SpringFestival => "春节",
            Self::LabourDay => "劳动节",
            Self::DragonBoat => "端午节",
            Self::MidAutumn => "中秋节",
            Self::NationalDay => "国庆节",
            Self::Christmas => "圣诞节",
        }
    }
    pub fn target(self, today: Date) -> Result<Date, String> {
        if !today.is_valid() {
            return Err("本地日期无效".into());
        }
        match self {
            Self::Custom => Err("自定义事件需要选择日期".into()),
            Self::NewYear => fixed(today, 1, 1),
            Self::LabourDay => fixed(today, 5, 1),
            Self::NationalDay => fixed(today, 10, 1),
            Self::Christmas => fixed(today, 12, 25),
            Self::SpringFestival => next_lunar_date(today, "正月初一"),
            Self::DragonBoat => next_lunar_date(today, "五月初五"),
            Self::MidAutumn => next_lunar_date(today, "八月十五"),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum CountMode {
    #[default]
    Down,
    Up,
}
impl CountMode {
    pub const fn key(self) -> &'static str {
        match self {
            Self::Down => "down",
            Self::Up => "up",
        }
    }
    pub fn parse(value: &str) -> Result<Self, String> {
        match value {
            "down" => Ok(Self::Down),
            "up" => Ok(Self::Up),
            _ => Err(format!("不支持的计数方式：{value}")),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct EventOptions {
    pub preset: Preset,
    pub yearly: bool,
    pub mode: CountMode,
}
impl EventOptions {
    pub fn validate(self) -> Result<(), String> {
        if self.preset != Preset::Custom && (self.yearly || self.mode == CountMode::Up) {
            return Err("节日预设自动年度倒数；正计时请使用自定义事件".into());
        }
        Ok(())
    }
    pub fn legacy(self) -> bool {
        self == Self::default()
    }
}

/// Stable ID and original chosen civil date. Annual resolution never mutates
/// this anchor, so a Feb 29 anniversary returns to Feb 29 in a leap year.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Event {
    pub id: u64,
    pub title: String,
    pub date: Date,
    pub options: EventOptions,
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

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Milestone {
    pub elapsed: i32,
    pub next: i32,
    pub remaining: i32,
    /// The exact civil date, or None when the next hundred is after 9999-12-31.
    pub date: Option<Date>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct Reading {
    pub title: String,
    pub target: Date,
    /// target - today, in natural days.
    pub days: i32,
    pub status: DateStatus,
    pub count_up: bool,
    pub milestone: Option<Milestone>,
    pub progress: f64,
}
impl Reading {
    pub fn label(&self) -> String {
        if let Some(m) = self.milestone {
            let elapsed = if m.elapsed == 0 {
                "第一天".into()
            } else {
                format!("已过去 {} 天", m.elapsed)
            };
            format!("{elapsed} · 距第 {} 天还有 {} 天", m.next, m.remaining)
        } else {
            self.status.label()
        }
    }
    pub fn preview(&self) -> String {
        let mut value = format!(
            "{} · {}\r\n{}",
            self.title,
            format_date(self.target),
            self.label()
        );
        if let Some(m) = self.milestone {
            let date = m
                .date
                .map(format_date)
                .unwrap_or_else(|| "超出公历范围".into());
            value.push_str(&format!(
                "\r\n下个百日：{date} · 本段进度 {:.0}%",
                self.progress * 100.
            ));
        }
        value
    }
}

/// Feb 29 is clamped to Feb 28 in common years, matching Lume's Fixed().
fn fixed(today: Date, month: u8, day: u8) -> Result<Date, String> {
    let candidate = |year| {
        Date::new(year, month, 1)
            .and_then(Date::last_of_month)
            .and_then(|last| Date::new(year, month, day.min(last.day)))
    };
    let this = candidate(today.year).ok_or("年度事件日期无效")?;
    if this >= today {
        Ok(this)
    } else {
        candidate(today.year + 1).ok_or_else(|| "下一次年度事件超出 9999-12-31".into())
    }
}

impl Event {
    pub fn target(&self, today: Date) -> Result<Date, String> {
        self.options.validate()?;
        if !today.is_valid() || !self.date.is_valid() {
            return Err("事件或本地日期不在支持范围内".into());
        }
        if self.options.preset != Preset::Custom {
            self.options.preset.target(today)
        } else if self.options.yearly && self.options.mode == CountMode::Down {
            fixed(today, self.date.month, self.date.day)
        } else {
            Ok(self.date)
        }
    }
    pub fn read(&self, today: Date) -> Result<Reading, String> {
        let target = self.target(today)?;
        let days = today
            .days_until(target)
            .ok_or("事件或本地日期不在支持范围内")?;
        let status = match days.cmp(&0) {
            std::cmp::Ordering::Greater => DateStatus::Remaining(days),
            std::cmp::Ordering::Equal => DateStatus::Today,
            std::cmp::Ordering::Less => DateStatus::Passed(-days),
        };
        let count_up = self.options.mode == CountMode::Up && days <= 0;
        let milestone = count_up.then(|| {
            let elapsed = -days;
            let next = (elapsed / 100 + 1) * 100;
            Milestone {
                elapsed,
                next,
                remaining: next - elapsed,
                date: target.add_days(next),
            }
        });
        let span = if self.options.preset != Preset::Custom || self.options.yearly {
            365.
        } else {
            100.
        };
        let progress = if count_up {
            (-days % 100) as f64 / 100.
        } else {
            (1. - days as f64 / span).clamp(0., 1.)
        };
        let title = if self.options.preset == Preset::Custom {
            self.title.clone()
        } else {
            self.options.preset.title().into()
        };
        Ok(Reading {
            title,
            target,
            days,
            status,
            count_up,
            milestone,
            progress,
        })
    }
    pub fn status(&self, today: Date) -> Result<DateStatus, String> {
        Ok(self.read(today)?.status)
    }
    pub fn display(&self, today: Date) -> Result<String, String> {
        let r = self.read(today)?;
        let yearly = if self.options.yearly && self.options.mode == CountMode::Down {
            " · 每年重复"
        } else {
            ""
        };
        Ok(format!(
            "{} · {} · {}{yearly}",
            r.title,
            format_date(r.target),
            r.label()
        ))
    }
}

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
        self.add_with_options(title, date, EventOptions::default())
    }
    pub fn add_with_options(
        &mut self,
        title: &str,
        date: Date,
        options: EventOptions,
    ) -> Result<u64, String> {
        validate_title(title)?;
        options.validate()?;
        if !date.is_valid() {
            return Err("事件日期无效".into());
        }
        if self.events.len() >= MAX_EVENTS {
            return Err(format!("最多保存 {MAX_EVENTS} 条倒数日事件"));
        }
        let id = self.next_id;
        let next_id = id.checked_add(1).ok_or("事件编号已耗尽")?;
        self.events.push(Event {
            id,
            title: title.trim().to_owned(),
            date,
            options,
        });
        self.next_id = next_id;
        Ok(id)
    }
    pub fn edit(&mut self, id: u64, title: &str, date: Date) -> Result<(), String> {
        let options = self.event(id).ok_or("所选事件不存在")?.options;
        self.edit_with_options(id, title, date, options)
    }
    pub fn edit_with_options(
        &mut self,
        id: u64,
        title: &str,
        date: Date,
        options: EventOptions,
    ) -> Result<(), String> {
        validate_title(title)?;
        options.validate()?;
        if !date.is_valid() {
            return Err("事件日期无效".into());
        }
        let event = self
            .events
            .iter_mut()
            .find(|event| event.id == id)
            .ok_or("所选事件不存在")?;
        event.title = title.trim().into();
        event.date = date;
        event.options = options;
        Ok(())
    }
    pub fn remove(&mut self, id: u64) -> Result<(), String> {
        let index = self
            .events
            .iter()
            .position(|event| event.id == id)
            .ok_or("所选事件不存在")?;
        self.events.remove(index);
        Ok(())
    }
    pub fn event(&self, id: u64) -> Option<&Event> {
        self.events.iter().find(|event| event.id == id)
    }
    pub fn validate(&self) -> Result<(), String> {
        if self.next_id == 0 || self.events.len() > MAX_EVENTS {
            return Err("倒数日配置的编号或事件数量无效".into());
        }
        let mut ids = std::collections::HashSet::with_capacity(self.events.len());
        for event in &self.events {
            if event.id == 0 || event.id >= self.next_id || !ids.insert(event.id) {
                return Err("倒数日配置包含重复或越界事件编号".into());
            }
            validate_title(&event.title)?;
            event.options.validate()?;
            if !event.date.is_valid() {
                return Err("倒数日配置包含无效日期".into());
            }
        }
        Ok(())
    }
    pub fn needs_v2(&self) -> bool {
        self.events.iter().any(|e| !e.options.legacy())
    }
}

pub fn validate_title(title: &str) -> Result<(), String> {
    let trimmed = title.trim();
    if trimmed.is_empty() {
        return Err("事件标题不能为空".into());
    }
    if trimmed.chars().count() > MAX_TITLE_CHARS {
        return Err(format!("事件标题不能超过 {MAX_TITLE_CHARS} 个字符"));
    }
    if trimmed.chars().any(char::is_control) {
        return Err("事件标题不能包含控制字符".into());
    }
    Ok(())
}

pub fn parse_date(value: &str) -> Result<Date, String> {
    let b = value.as_bytes();
    if b.len() != 10
        || b[4] != b'-'
        || b[7] != b'-'
        || !b
            .iter()
            .enumerate()
            .all(|(i, b)| i == 4 || i == 7 || b.is_ascii_digit())
    {
        return Err("日期必须使用 YYYY-MM-DD 格式".into());
    }
    Date::new(
        value[..4].parse().unwrap(),
        value[5..7].parse().unwrap(),
        value[8..].parse().unwrap(),
    )
    .ok_or_else(|| "日期不是有效的公历日期".into())
}
pub fn format_date(date: Date) -> String {
    format!("{:04}-{:02}-{:02}", date.year, date.month, date.day)
}
pub fn format_status(event: &Event, today: Date) -> Result<String, String> {
    Ok(event.read(today)?.label())
}

pub fn self_check() -> Result<(), String> {
    let today = parse_date("2024-02-28")?;
    let mut doc = Document::default();
    let leap = doc.add("闰日", parse_date("2024-02-29")?)?;
    if doc.event(leap).unwrap().status(today)? != DateStatus::Remaining(1)
        || Preset::SpringFestival.target(parse_date("2026-02-16")?)? != parse_date("2026-02-17")?
    {
        return Err("倒数日公历/农历自检失败".into());
    }
    let up = doc.add_with_options(
        "纪念日",
        parse_date("2024-01-01")?,
        EventOptions {
            mode: CountMode::Up,
            ..EventOptions::default()
        },
    )?;
    let r = doc.event(up).unwrap().read(parse_date("2024-04-10")?)?;
    if r.milestone.map(|m| (m.elapsed, m.next, m.remaining)) != Some((100, 200, 100)) {
        return Err("百日里程碑自检失败".into());
    }
    doc.validate()
}

#[cfg(test)]
mod tests {
    use super::*;
    fn d(y: i32, m: u8, day: u8) -> Date {
        Date::new(y, m, day).unwrap()
    }
    fn custom(date: Date, yearly: bool, mode: CountMode) -> Event {
        Event {
            id: 1,
            title: "纪念日".into(),
            date,
            options: EventOptions {
                preset: Preset::Custom,
                yearly,
                mode,
            },
        }
    }
    #[test]
    fn exact_dates_natural_days_and_century_leap_rules() {
        assert_eq!(parse_date("1601-01-01"), Ok(Date::MIN));
        assert_eq!(parse_date("9999-12-31"), Ok(Date::MAX));
        assert_eq!(parse_date("2024-02-29"), Ok(d(2024, 2, 29)));
        for s in [
            "2024-2-29",
            "2024-02-9",
            "2024/02/29",
            "2024-02-30",
            "2100-02-29",
            "0000-01-01",
            "２０２４-02-29",
        ] {
            assert!(parse_date(s).is_err(), "{s}");
        }
        let e = custom(d(2024, 2, 29), false, CountMode::Down);
        assert_eq!(e.status(d(2024, 2, 28)).unwrap(), DateStatus::Remaining(1));
        assert_eq!(e.status(d(2024, 2, 29)).unwrap(), DateStatus::Today);
        assert_eq!(e.status(d(2024, 3, 1)).unwrap(), DateStatus::Passed(1));
        assert_eq!(
            custom(d(2000, 2, 29), false, CountMode::Down)
                .read(d(1999, 12, 31))
                .unwrap()
                .days,
            60
        );
        assert_eq!(
            custom(d(2100, 3, 1), false, CountMode::Down)
                .read(d(2099, 12, 31))
                .unwrap()
                .days,
            60
        );
    }
    #[test]
    fn all_eight_presets_and_solar_year_rollovers() {
        assert_eq!(Preset::ALL.len(), 8);
        assert_eq!(
            Preset::UI_ALL,
            [
                Preset::SpringFestival,
                Preset::NewYear,
                Preset::LabourDay,
                Preset::DragonBoat,
                Preset::MidAutumn,
                Preset::NationalDay,
                Preset::Christmas,
                Preset::Custom,
            ]
        );
        for p in Preset::ALL {
            assert_eq!(Preset::parse(p.key()), Ok(p));
        }
        assert!(Preset::parse("unknown").is_err());
        for (p, m, day) in [
            (Preset::NewYear, 1, 1),
            (Preset::LabourDay, 5, 1),
            (Preset::NationalDay, 10, 1),
            (Preset::Christmas, 12, 25),
        ] {
            let target = d(2026, m, day);
            assert_eq!(p.target(target).unwrap(), target);
            assert_eq!(
                p.target(target.add_days(1).unwrap()).unwrap(),
                d(2027, m, day)
            );
        }
        assert_eq!(
            Preset::NewYear.target(d(2026, 12, 31)).unwrap(),
            d(2027, 1, 1)
        );
        assert_eq!(
            Preset::Christmas.target(d(9999, 12, 25)).unwrap(),
            d(9999, 12, 25)
        );
        assert!(Preset::Christmas.target(Date::MAX).is_err());
    }
    #[test]
    fn lunar_festivals_include_today_and_roll_after_today() {
        assert_eq!(
            Preset::DragonBoat.target(d(2009, 6, 27)).unwrap(),
            d(2010, 6, 16)
        );
        for (p, dates) in [
            (
                Preset::SpringFestival,
                [d(2024, 2, 10), d(2025, 1, 29), d(2026, 2, 17)],
            ),
            (
                Preset::DragonBoat,
                [d(2024, 6, 10), d(2025, 5, 31), d(2026, 6, 19)],
            ),
            (
                Preset::MidAutumn,
                [d(2024, 9, 17), d(2025, 10, 6), d(2026, 9, 25)],
            ),
        ] {
            for date in dates {
                assert_eq!(p.target(date.add_days(-1).unwrap()).unwrap(), date);
                assert_eq!(p.target(date).unwrap(), date);
            }
            for pair in dates.windows(2) {
                assert_eq!(p.target(pair[0].add_days(1).unwrap()).unwrap(), pair[1]);
            }
        }
        assert_eq!(
            Preset::SpringFestival.target(d(2026, 12, 31)).unwrap(),
            d(2027, 2, 6)
        );
        assert!(Preset::SpringFestival.target(d(2100, 12, 31)).is_err());
        assert!(Preset::DragonBoat.target(d(1899, 12, 31)).is_err());
    }
    #[test]
    fn annual_leap_anchor_survives_common_years_and_boundaries() {
        let e = custom(d(2024, 2, 29), true, CountMode::Down);
        for (today, expected) in [
            (d(2025, 2, 27), d(2025, 2, 28)),
            (d(2025, 2, 28), d(2025, 2, 28)),
            (d(2025, 3, 1), d(2026, 2, 28)),
            (d(2027, 3, 1), d(2028, 2, 29)),
            (d(2099, 12, 31), d(2100, 2, 28)),
        ] {
            assert_eq!(e.target(today).unwrap(), expected);
        }
        assert_eq!(e.date, d(2024, 2, 29));
        assert_eq!(
            custom(d(2020, 1, 1), true, CountMode::Down)
                .target(d(2026, 12, 31))
                .unwrap(),
            d(2027, 1, 1)
        );
        assert!(e.target(Date::MAX).is_err());
    }
    #[test]
    fn count_up_each_hundred_and_future_anchor_are_exact() {
        let e = custom(d(2024, 1, 1), true, CountMode::Up);
        for elapsed in [0, 1, 99, 100, 101, 199, 200, 299, 300, 999, 1000] {
            let r = e.read(e.date.add_days(elapsed).unwrap()).unwrap();
            let m = r.milestone.unwrap();
            let next = (elapsed / 100 + 1) * 100;
            assert_eq!(
                (m.elapsed, m.next, m.remaining, m.date),
                (elapsed, next, next - elapsed, e.date.add_days(next))
            );
            assert_eq!(r.progress, (elapsed % 100) as f64 / 100.);
            assert_eq!(r.target, e.date);
        }
        assert_eq!(
            e.read(d(2024, 4, 9)).unwrap().milestone.unwrap().elapsed,
            99
        );
        assert_eq!(
            e.read(d(2024, 4, 10)).unwrap().milestone.unwrap().elapsed,
            100
        );
        let future = e.read(d(2023, 12, 31)).unwrap();
        assert_eq!(future.status, DateStatus::Remaining(1));
        assert!(!future.count_up && future.milestone.is_none());
        let last = custom(Date::MAX, false, CountMode::Up)
            .read(Date::MAX)
            .unwrap();
        assert_eq!(last.milestone.unwrap().date, None);
        let max = custom(Date::MIN, false, CountMode::Up)
            .read(Date::MAX)
            .unwrap()
            .milestone
            .unwrap();
        assert_eq!(
            (max.elapsed, max.next, max.remaining),
            (3_067_670, 3_067_700, 30)
        );
    }
    #[test]
    fn progress_is_bounded_and_regular_ids_and_edits_remain_stable() {
        let mut doc = Document::default();
        let a = doc.add("first", d(2024, 1, 1)).unwrap();
        doc.remove(a).unwrap();
        let b = doc
            .add_with_options(
                "second",
                d(2024, 2, 29),
                EventOptions {
                    yearly: true,
                    ..EventOptions::default()
                },
            )
            .unwrap();
        doc.edit(b, "updated", d(2024, 2, 29)).unwrap();
        assert_eq!((a, b), (1, 2));
        assert!(doc.event(b).unwrap().options.yearly);
        assert!(doc.add(" ", Date::MIN).is_err());
        assert!(doc.add(&"x".repeat(121), Date::MIN).is_err());
        assert!(doc
            .add_with_options(
                "bad",
                Date::MIN,
                EventOptions {
                    preset: Preset::Christmas,
                    mode: CountMode::Up,
                    yearly: false
                }
            )
            .is_err());
        for today in [Date::MIN, d(2024, 2, 28), d(2024, 2, 29), Date::MAX] {
            let r = custom(d(2024, 2, 29), false, CountMode::Down)
                .read(today)
                .unwrap();
            assert!((0.0..=1.0).contains(&r.progress));
        }
        doc.validate().unwrap();
    }
}
