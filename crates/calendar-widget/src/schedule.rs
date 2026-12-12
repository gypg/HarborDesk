//! Local civil schedules, linked to the existing shared task UUID. No task
//! schema migration: date-only tasks and recurring sources stay in their stores.
mod service;
mod store;
#[cfg(test)]
mod tests;
use crate::{BoardView, CalendarState, Date};
use harbor_task_series::{ProjectionState, SeriesSnapshot};
use harbor_todo_core::{CivilDate, Task};
use serde::{Deserialize, Serialize};
pub use service::{toggle, Draft, EditSession, Repeat};
use std::collections::BTreeMap;
pub use store::{TimeStore, FILE_NAME};

pub fn civil(d: Date) -> CivilDate {
    CivilDate::new(d.year as u16, d.month, d.day).expect("valid date")
}
pub fn date(d: CivilDate) -> Option<Date> {
    Date::new(d.year().into(), d.month(), d.day())
}
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub struct LocalTime {
    pub date: Date,
    pub minute: u16,
}
impl LocalTime {
    pub fn new(date: Date, minute: u16) -> Result<Self, String> {
        if !date.is_valid() || minute >= 1440 {
            return Err("日期或时分越界".into());
        }
        Ok(Self { date, minute })
    }
    pub fn parse(s: &str) -> Result<Self, String> {
        let b = s.as_bytes();
        if b.len() != 16
            || !b.is_ascii()
            || b[10] != b' '
            || b[13] != b':'
            || !b[11..13].iter().chain(&b[14..16]).all(u8::is_ascii_digit)
        {
            return Err("时间格式为 YYYY-MM-DD HH:MM".into());
        }
        let d = s[..10]
            .parse::<CivilDate>()
            .ok()
            .and_then(date)
            .ok_or("日程日期无效")?;
        let h = s[11..13].parse::<u16>().map_err(|_| "小时无效")?;
        let m = s[14..].parse::<u16>().map_err(|_| "分钟无效")?;
        if h > 23 || m > 59 {
            return Err("小时或分钟越界".into());
        }
        Self::new(d, h * 60 + m)
    }
    pub fn text(self) -> String {
        format!(
            "{} {:02}:{:02}",
            civil(self.date),
            self.minute / 60,
            self.minute % 60
        )
    }
    pub fn scalar(self) -> i64 {
        i64::from(Date::MIN.days_until(self.date).unwrap()) * 1440 + i64::from(self.minute)
    }
    pub fn add(self, minutes: i64) -> Option<Self> {
        let n = i64::from(self.minute).checked_add(minutes)?;
        Some(Self {
            date: self
                .date
                .add_days(i32::try_from(n.div_euclid(1440)).ok()?)?,
            minute: n.rem_euclid(1440) as u16,
        })
    }
}
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Timing {
    pub due_date: CivilDate,
    pub start_minute: u16,
    pub duration_minutes: u32,
}
impl Timing {
    pub fn between(start: LocalTime, end: LocalTime) -> Result<Self, String> {
        LocalTime::new(start.date, start.minute)?;
        LocalTime::new(end.date, end.minute)?;
        let duration = end.scalar() - start.scalar();
        let out = Self {
            due_date: civil(start.date),
            start_minute: start.minute,
            duration_minutes: u32::try_from(duration).map_err(|_| "结束必须晚于开始")?,
        };
        out.validate()?;
        Ok(out)
    }
    pub fn validate(&self) -> Result<(), String> {
        let d = date(self.due_date).ok_or("时间侧车日期超出日历范围")?;
        if self.start_minute >= 1440
            || !(1..=31 * 1440).contains(&self.duration_minutes)
            || LocalTime::new(d, self.start_minute)?
                .add(self.duration_minutes.into())
                .is_none()
        {
            return Err("日程必须为正时长，最多31天且不越日期上限".into());
        }
        Ok(())
    }
    pub fn occurrence(&self, task: &Task, day: Date) -> Option<Span> {
        if task.fields.due_date != Some(self.due_date) {
            return None;
        }
        let start = LocalTime::new(day, self.start_minute).ok()?;
        Some(Span {
            start,
            end: start.add(self.duration_minutes.into())?,
        })
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Span {
    pub start: LocalTime,
    pub end: LocalTime,
}
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Times {
    pub version: u32,
    pub generation: u64,
    #[serde(deserialize_with = "unique_tasks")]
    pub tasks: BTreeMap<String, Timing>,
}
fn unique_tasks<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<BTreeMap<String, Timing>, D::Error> {
    struct Unique;
    impl<'de> serde::de::Visitor<'de> for Unique {
        type Value = BTreeMap<String, Timing>;
        fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
            f.write_str("at most 10000 unique task UUID timing entries")
        }
        fn visit_map<M: serde::de::MapAccess<'de>>(
            self,
            mut map: M,
        ) -> Result<Self::Value, M::Error> {
            let mut tasks = BTreeMap::new();
            while let Some((id, timing)) = map.next_entry::<String, Timing>()? {
                if tasks.insert(id, timing).is_some() {
                    return Err(serde::de::Error::custom("duplicate task UUID"));
                }
                if tasks.len() > 10000 {
                    return Err(serde::de::Error::custom("too many task timings"));
                }
            }
            Ok(tasks)
        }
    }
    deserializer.deserialize_map(Unique)
}
impl Default for Times {
    fn default() -> Self {
        Self::empty()
    }
}
impl Times {
    pub fn empty() -> Self {
        Self {
            version: 1,
            generation: 0,
            tasks: BTreeMap::new(),
        }
    }
    pub fn validate(&self) -> Result<(), String> {
        if self.version != 1 {
            return Err(format!("日程时间版本 {} 保持只读", self.version));
        }
        if self.tasks.len() > 10000 {
            return Err("日程时间记录过多".into());
        }
        for (id, t) in &self.tasks {
            let b = id.as_bytes();
            if b.len() != 36
                || !b.iter().enumerate().all(|(i, c)| {
                    if [8, 13, 18, 23].contains(&i) {
                        *c == b'-'
                    } else {
                        c.is_ascii_hexdigit() && !c.is_ascii_uppercase()
                    }
                })
                || b[14] != b'4'
                || !matches!(b[19], b'8' | b'9' | b'a' | b'b')
            {
                return Err("时间侧车 task UUID 无效".into());
            }
            t.validate()?;
        }
        Ok(())
    }
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Row {
    pub source: Task,
    pub day: Date,
    pub completed: bool,
    pub recurring: bool,
    pub rule_revision: Option<u64>,
    pub span: Option<Span>,
}
impl Row {
    pub fn caption(&self) -> String {
        let when = self
            .span
            .map(|s| format!("{} → {}", s.start.text(), s.end.text()))
            .unwrap_or_else(|| format!("{} 全天", civil(self.day)));
        format!(
            "{when} {}{} {}",
            if self.completed {
                "[完成]"
            } else {
                "[待办]"
            },
            if self.recurring { "[重复]" } else { "" },
            self.source.fields.title.replace(['\r', '\n', '\t'], " ")
        )
    }
}
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Agenda {
    pub rows: Vec<Row>,
    pub next: Option<Row>,
    pub dates: Vec<Date>,
    pub total: usize,
    pub error: Option<String>,
}
/// Half-open intervals are clipped to each day; midnight end never leaks into
/// the following day. Lane counts are assigned per connected overlap group.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Block {
    pub row: usize,
    pub day: Date,
    pub start: u16,
    pub end: u16,
    pub lane: usize,
    pub lanes: usize,
}
impl Agenda {
    pub fn blocks(&self) -> Vec<Block> {
        let mut out = Vec::new();
        for day in &self.dates {
            let zero = LocalTime {
                date: *day,
                minute: 0,
            }
            .scalar();
            let mut blocks: Vec<_> = self
                .rows
                .iter()
                .enumerate()
                .filter_map(|(row, r)| {
                    let s = r.span?;
                    let start = (s.start.scalar() - zero).max(0);
                    let end = (s.end.scalar() - zero).min(1440);
                    (start < end).then_some(Block {
                        row,
                        day: *day,
                        start: start as u16,
                        end: end as u16,
                        lane: 0,
                        lanes: 1,
                    })
                })
                .collect();
            blocks.sort_by_key(|b| (b.start, b.end, b.row));
            let mut begin = 0;
            while begin < blocks.len() {
                let mut end = begin + 1;
                let mut finish = blocks[begin].end;
                while end < blocks.len() && blocks[end].start < finish {
                    finish = finish.max(blocks[end].end);
                    end += 1;
                }
                let mut lane_ends: Vec<u16> = Vec::new();
                for b in &mut blocks[begin..end] {
                    b.lane = lane_ends
                        .iter()
                        .position(|e| *e <= b.start)
                        .unwrap_or(lane_ends.len());
                    if b.lane == lane_ends.len() {
                        lane_ends.push(b.end);
                    } else {
                        lane_ends[b.lane] = b.end;
                    }
                }
                let lanes = lane_ends.len();
                for b in &mut blocks[begin..end] {
                    b.lanes = lanes;
                }
                begin = end;
            }
            out.extend(blocks);
        }
        out
    }
}
pub fn project(
    state: &CalendarState,
    tasks: &[Task],
    series: &SeriesSnapshot,
    times: &Times,
    now: LocalTime,
) -> Agenda {
    if let Err(error) = LocalTime::new(now.date, now.minute) {
        return Agenda {
            error: Some(error),
            ..Default::default()
        };
    }
    let (first, last) = if state.preferences().view == BoardView::All {
        (now.date, now.date.add_days(13).unwrap_or(Date::MAX))
    } else {
        state.board_range()
    };
    let dates = (0..=first.days_until(last).unwrap())
        .filter_map(|n| first.add_days(n))
        .collect();
    let mut ordered = BTreeMap::new();
    let mut total = 0;
    let mut next: Option<Row> = None;
    let mut add =
        |task: &Task, day: Date, completed: bool, recurring: bool, rule_revision: Option<u64>| {
            let span = times
                .tasks
                .get(&task.id)
                .and_then(|t| t.occurrence(task, day));
            let visible = if let Some(s) = span {
                s.start.date <= last
                    && (s.end.date > first || (s.end.date == first && s.end.minute > 0))
            } else {
                first <= day && day <= last
            };
            if !visible {
                return;
            }
            if state.preferences().view == BoardView::All
                && (completed || span.is_some_and(|s| s.end <= now))
            {
                return;
            }
            total += 1;
            let key = (
                span.map(|s| s.start).unwrap_or(LocalTime {
                    date: day,
                    minute: 0,
                }),
                task.id.clone(),
                day,
            );
            if !completed
                && span.is_some_and(|s| {
                    s.end > now && s.start.date <= now.date.add_days(13).unwrap_or(Date::MAX)
                })
                && next.as_ref().is_none_or(|r| key.0 < r.span.unwrap().start)
            {
                next = Some(Row {
                    source: task.clone(),
                    day,
                    completed,
                    recurring,
                    rule_revision,
                    span,
                });
            }
            if ordered.len() < 1000 || ordered.last_key_value().is_some_and(|(k, _)| &key < k) {
                ordered.insert(
                    key,
                    Row {
                        source: task.clone(),
                        day,
                        completed,
                        recurring,
                        rule_revision,
                        span,
                    },
                );
                if ordered.len() > 1000 {
                    ordered.pop_last();
                }
            }
        };
    for task in tasks.iter().filter(|t| !t.deleted) {
        if !task.completed && series.rules.iter().any(|r| r.source_id == task.id) {
            continue;
        }
        if let Some(day) = task.fields.due_date.and_then(date) {
            add(task, day, task.completed, false, None);
        }
    }
    let low = first.add_days(-31).unwrap_or(Date::MIN);
    let error = series
        .visit_range(tasks, civil(low), civil(last), |task, day, _, status| {
            if let Some(day) = date(day) {
                add(
                    task,
                    day,
                    status == ProjectionState::Done,
                    true,
                    series
                        .rules
                        .iter()
                        .find(|r| r.source_id == task.id)
                        .map(|r| r.revision),
                );
            }
        })
        .err()
        .map(|e| format!("重复投影失败：{e}"));
    let rows = ordered.into_values().collect();
    Agenda {
        rows,
        next,
        dates,
        total,
        error,
    }
}
