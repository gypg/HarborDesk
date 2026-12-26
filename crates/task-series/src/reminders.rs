//! Production bridge: rules are locked through the task outbox commit. Every
//! delivery carries both source revision and rule revision plus occurrence day.
use super::*;
use harbor_todo_core::{delivery::Occurrence, ReminderBatch};

impl From<harbor_todo_core::Error> for Error {
    fn from(error: harbor_todo_core::Error) -> Self {
        Self::Todo(error)
    }
}

pub fn complete(dir: &Path, key: &harbor_todo_core::delivery::DeliveryKey) -> Result<bool, Error> {
    let series = SeriesStore::open(dir)?;
    let lock = SeriesLock::acquire(&series.lock_path())?;
    let store = Store::open(dir)?;
    pump_locked(&series, &store, utc_now_ms())?;
    store.complete_acknowledged(key, |task, day| {
        series.change_exception_locked(&lock, task, day, Some(ExceptionState::Done), key.rule_revision)?;
        Ok(())
    })
}

pub fn pump(dir: &Path, now: i64) -> Result<ReminderBatch, Error> {
    if now < 0 {
        return Err(Error::InvalidInput);
    }
    let store = Store::open(dir).map_err(Error::Todo)?;
    if !dir.join(harbor_todo_core::STORE_FILE_NAME).exists() {
        return store.claim_due(now).map_err(Error::Todo);
    }
    let series = SeriesStore::open(dir)?;
    let _lock = SeriesLock::acquire(&series.lock_path())?;
    pump_locked(&series, &store, now)
}

fn pump_locked(series: &SeriesStore, store: &Store, now: i64) -> Result<ReminderBatch, Error> {
    let rules = series.read()?;
    let tasks = store.list(Query::All).map_err(Error::Todo)?;
    let history = store.deliveries().map_err(Error::Todo)?;
    let mut occurrences = vec![];
    let recurring: Vec<_> = rules.rules.iter().map(|r| r.source_id.clone()).collect();
    let today = local_date(now)?;
    for task in tasks.iter().filter(|t| !t.completed && !t.deleted) {
        let (Some(anchor), Some(at), Some(rule)) = (
            task.fields.due_date,
            task.fields.reminder_at_ms,
            rules.rules.iter().find(|r| r.source_id == task.id),
        ) else {
            continue;
        };
        // Include future occurrences whose reminder precedes their due date,
        // even when the lead time is several civil days. UTC comparison below
        // remains authoritative across local DST and system clock changes.
        let lead = (ordinal(anchor) - ordinal(local_date(at)?)).max(0);
        let mut through = add_days(today, lead + 1).ok_or(Error::InvalidDate)?;
        // A backward clock must not drop ACKs/leases from days already seen.
        // Re-project those exact days under the current rules as well, so rule
        // edits and Done/Skip still withdraw stale deliveries under the lock.
        for d in history
            .iter()
            .filter(|d| d.key.task_id == task.id && d.task_revision == task.revision)
        {
            if let Ok(day) = d.key.occurrence.parse::<CivilDate>() {
                through = through.max(day);
            }
        }
        if anchor > through {
            continue;
        }
        let one = SeriesSnapshot {
            rules: vec![rule.clone()],
        };
        // A long-lived rule is traversed in engine-bounded windows, retaining
        // stable ACK identities rather than silently discarding old history.
        let mut from = anchor;
        loop {
            let end = add_days(from, i64::from(MAX_RANGE_DAYS) - 1)
                .unwrap_or(through)
                .min(through);
            let mut conversion_error = None;
            one.visit_range(std::slice::from_ref(task), from, end, |t, day, _, state| {
                if state != ProjectionState::Pending {
                    return;
                }
                match occurrence_time(at, anchor, day) {
                    Ok(scheduled_at_ms) => occurrences.push(Occurrence {
                        task_id: t.id.clone(),
                        task_revision: t.revision,
                        rule_revision: rule.revision,
                        date: day,
                        scheduled_at_ms,
                    }),
                    Err(e) => conversion_error = Some(e),
                }
            })?;
            if let Some(e) = conversion_error {
                return Err(e);
            }
            if end == through {
                break;
            }
            from = add_days(end, 1).ok_or(Error::InvalidDate)?;
        }
    }
    store
        .publish_due(now, &occurrences, &recurring)
        .map_err(Error::Todo)
}

pub fn lease(
    dir: &Path,
    source: &str,
    now: i64,
) -> Result<Option<harbor_todo_core::delivery::DeliveryAttempt>, Error> {
    lease_with_clock(dir, source, || now)
}

pub fn lease_now(
    dir: &Path,
    source: &str,
) -> Result<Option<harbor_todo_core::delivery::DeliveryAttempt>, Error> {
    lease_with_clock(dir, source, utc_now_ms)
}

fn lease_with_clock(
    dir: &Path,
    source: &str,
    clock: impl FnOnce() -> i64,
) -> Result<Option<harbor_todo_core::delivery::DeliveryAttempt>, Error> {
    if !dir.join(harbor_todo_core::STORE_FILE_NAME).exists() {
        return Ok(None);
    }
    let series = SeriesStore::open(dir)?;
    let _lock = SeriesLock::acquire(&series.lock_path())?;
    let now = clock();
    let store = Store::open(dir).map_err(Error::Todo)?;
    pump_locked(&series, &store, now)?;
    store.lease_delivery(source, now).map_err(Error::Todo)
}

pub fn acknowledge(
    dir: &Path,
    source: &str,
    attempt: &harbor_todo_core::delivery::DeliveryAttempt,
) -> Result<bool, Error> {
    let series = SeriesStore::open(dir)?;
    let _lock = SeriesLock::acquire(&series.lock_path())?;
    let store = Store::open(dir).map_err(Error::Todo)?;
    pump_locked(&series, &store, utc_now_ms())?;
    store.ack_delivery(source, attempt).map_err(Error::Todo)
}

fn add_days(date: CivilDate, days: i64) -> Option<CivilDate> {
    // Bounded civil iteration is shared with the recurrence engine.
    let mut d = to_recurrence_date(date).ok()?;
    for _ in 0..days {
        d = d.next_day()?;
    }
    from_recurrence_date(d).ok()
}

#[cfg(windows)]
mod clock {
    use super::*;
    #[repr(C)]
    #[derive(Default, Clone, Copy)]
    struct SystemTime {
        year: u16,
        month: u16,
        weekday: u16,
        day: u16,
        hour: u16,
        minute: u16,
        second: u16,
        millis: u16,
    }
    #[repr(C)]
    #[derive(Default)]
    struct FileTime {
        low: u32,
        high: u32,
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn FileTimeToSystemTime(f: *const FileTime, s: *mut SystemTime) -> i32;
        fn SystemTimeToFileTime(s: *const SystemTime, f: *mut FileTime) -> i32;
        fn SystemTimeToTzSpecificLocalTime(
            t: *const std::ffi::c_void,
            u: *const SystemTime,
            l: *mut SystemTime,
        ) -> i32;
        fn TzSpecificLocalTimeToSystemTime(
            t: *const std::ffi::c_void,
            l: *const SystemTime,
            u: *mut SystemTime,
        ) -> i32;
    }
    fn local(ms: i64) -> Result<SystemTime, Error> {
        let ticks = (ms as u64)
            .checked_mul(10000)
            .and_then(|v| v.checked_add(116444736000000000))
            .ok_or(Error::InvalidDate)?;
        let f = FileTime {
            low: ticks as u32,
            high: (ticks >> 32) as u32,
        };
        let mut u = SystemTime::default();
        let mut l = SystemTime::default();
        if unsafe { FileTimeToSystemTime(&f, &mut u) } == 0
            || unsafe { SystemTimeToTzSpecificLocalTime(std::ptr::null(), &u, &mut l) } == 0
        {
            return Err(Error::InvalidDate);
        }
        Ok(l)
    }
    pub fn date(ms: i64) -> Result<CivilDate, Error> {
        let l = local(ms)?;
        CivilDate::new(l.year, l.month as u8, l.day as u8).map_err(|_| Error::InvalidDate)
    }
    pub fn occurrence(at: i64, anchor: CivilDate, day: CivilDate) -> Result<i64, Error> {
        let mut l = local(at)?;
        let original =
            CivilDate::new(l.year, l.month as u8, l.day as u8).map_err(|_| Error::InvalidDate)?;
        let shift = ordinal(day) - ordinal(anchor);
        let shifted = add_days(original, shift).ok_or(Error::InvalidDate)?;
        l.year = shifted.year();
        l.month = shifted.month().into();
        l.day = shifted.day().into();
        let mut u = SystemTime::default();
        let mut f = FileTime::default();
        if unsafe { TzSpecificLocalTimeToSystemTime(std::ptr::null(), &l, &mut u) } == 0
            || unsafe { SystemTimeToFileTime(&u, &mut f) } == 0
        {
            return Err(Error::InvalidDate);
        }
        let ticks = (u64::from(f.high) << 32) | u64::from(f.low);
        i64::try_from(
            ticks
                .checked_sub(116444736000000000)
                .ok_or(Error::InvalidDate)?
                / 10000,
        )
        .map_err(|_| Error::InvalidDate)
    }
}
#[cfg(windows)]
fn local_date(ms: i64) -> Result<CivilDate, Error> {
    clock::date(ms)
}
#[cfg(windows)]
fn occurrence_time(at: i64, anchor: CivilDate, day: CivilDate) -> Result<i64, Error> {
    clock::occurrence(at, anchor, day)
}
#[cfg(not(windows))]
fn local_date(ms: i64) -> Result<CivilDate, Error> {
    add_days(CivilDate::new(1970, 1, 1).unwrap(), ms / 86400000).ok_or(Error::InvalidDate)
}
#[cfg(not(windows))]
fn occurrence_time(at: i64, anchor: CivilDate, day: CivilDate) -> Result<i64, Error> {
    at.checked_add((ordinal(day) - ordinal(anchor)) * 86400000)
        .ok_or(Error::InvalidDate)
}

pub fn utc_now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis().min(i64::MAX as u128) as i64)
        .unwrap_or(0)
}

/// Background owner independent of any editor HWND. Drop wakes and joins it.
pub struct Background {
    stop: std::sync::mpsc::Sender<()>,
    join: Option<std::thread::JoinHandle<()>>,
    status: std::sync::Arc<std::sync::Mutex<BackgroundStatus>>,
}
#[derive(Clone, Debug, Default)]
pub struct BackgroundStatus {
    pub last_attempt_ms: i64,
    pub last_error: Option<String>,
}
impl Background {
    pub fn start(dir: PathBuf) -> Self {
        let (stop, rx) = std::sync::mpsc::channel();
        let status = std::sync::Arc::new(std::sync::Mutex::new(BackgroundStatus::default()));
        let report = status.clone();
        let join = std::thread::spawn(move || loop {
            let now = utc_now_ms();
            let error = pump(&dir, now).err().map(|e| e.to_string());
            if let Ok(mut s) = report.lock() {
                *s = BackgroundStatus {
                    last_attempt_ms: now,
                    last_error: error,
                };
            }
            match rx.recv_timeout(Duration::from_secs(1)) {
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                _ => break,
            }
        });
        Self {
            stop,
            join: Some(join),
            status,
        }
    }
    pub fn status(&self) -> BackgroundStatus {
        self.status.lock().map(|s| s.clone()).unwrap_or_default()
    }
}
impl Drop for Background {
    fn drop(&mut self) {
        let _ = self.stop.send(());
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
    }
}
