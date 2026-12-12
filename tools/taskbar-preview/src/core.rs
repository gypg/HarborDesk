use serde::{Deserialize, Serialize};

pub const ABS_AUTOHIDE: u32 = 1;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Snapshot {
    pub flags: u32,
    pub epoch: u64,
    pub revision: u64,
    pub bit_revision: u64,
    pub owner: Option<String>,
    pub restored: Option<String>,
    pub supported: bool,
}

impl Snapshot {
    pub fn initial(flags: u32) -> Self {
        Self { flags, epoch: 1, revision: 0, bit_revision: 0,
            owner: None, restored: None, supported: true }
    }
    pub fn autohide(&self) -> bool { self.flags & ABS_AUTOHIDE != 0 }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct Error { pub code: &'static str }

impl Error {
    pub const fn new(code: &'static str) -> Self { Self { code } }
    pub fn chinese(self) -> &'static str {
        match self.code {
            "read_only" => "真实任务栏为只读；请使用隔离后端体验预览和还原。",
            "user_changed" => "用户或其他程序已更改自动隐藏；保留现状，恢复记录仍在。",
            "explorer_changed" => "Explorer 身份已变化；停止恢复并保留记录，未重新断言隐藏。",
            "unsupported" => "当前后端或系统任务栏不支持可靠读取／所有权证明。",
            "journal_invalid" => "恢复记录损坏；原文件保留，预览已停止。",
            "journal_future" => "恢复记录来自未来版本；原文件保留，预览已停止。",
            "backend_invalid" => "隔离任务栏状态损坏或版本不支持，未写入。",
            "busy" => "同一隔离配置已由另一进程持有。",
            "wal_write" => "写前恢复记录未能可靠落盘；未继续修改任务栏。",
            "readback" => "写入后状态尚未得到确认；恢复记录保留。",
            "backend_write" => "隔离后端写入失败；恢复记录保留。",
            "shell_missing" => "未找到可验证的系统 Explorer 任务栏；当前为只读不可用。",
            "shell_changed" => "读取期间系统任务栏身份发生变化，请刷新。",
            "query_running" => "正在读取系统任务栏；不会写入系统设置。",
            _ => "操作未完成；状态和恢复记录已保留，请查看错误代码。",
        }
    }
}
impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} ({})", self.chinese(), self.code)
    }
}
impl std::error::Error for Error {}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Record {
    pub version: u32,
    pub transaction: String,
    pub original: Snapshot,
    pub phase: Phase,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase { Prepared, Applied, Restoring }

pub trait Backend {
    fn read(&mut self) -> Result<Snapshot, Error>;
    /// The adapter must compare `expected` under its lock, merge only bit 1,
    /// and provide ownership/ABA proof. Shell reads alone cannot provide that.
    fn set_owned(&mut self, expected: &Snapshot, value: bool, transaction: &str,
                 restoring: bool) -> Result<Snapshot, Error>;
    fn writable(&self) -> bool;
}

pub trait Journal {
    fn load(&mut self) -> Result<Option<Record>, Error>;
    /// Must durably flush the write-ahead record BEFORE returning success.
    fn save(&mut self, record: &Record) -> Result<(), Error>;
    fn clear(&mut self) -> Result<(), Error>;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome { Unchanged, Previewing, Restored, NoPending }

pub struct Controller<B: Backend, J: Journal> {
    pub backend: B,
    pub journal: J,
}

impl<B: Backend, J: Journal> Controller<B, J> {
    pub fn new(backend: B, journal: J) -> Self { Self { backend, journal } }

    pub fn preview(&mut self, transaction: String) -> Result<Outcome, Error> {
        self.preview_checkpoint(transaction, |_| {})
    }

    /// The checkpoint is for deterministic isolated crash tests; production
    /// callers use preview(). A crash never skips the durable prepared record.
    pub fn preview_checkpoint(&mut self, transaction: String,
        mut checkpoint: impl FnMut(&str)) -> Result<Outcome, Error> {
        if !self.backend.writable() { return Err(Error::new("read_only")); }
        if transaction.is_empty() || transaction.len() > 128 {
            return Err(Error::new("invalid_transaction"));
        }
        if self.journal.load()?.is_some() { return Err(Error::new("pending_recovery")); }
        let original = self.backend.read()?;
        if !original.supported { return Err(Error::new("unsupported")); }
        if original.owner.is_some() { return Err(Error::new("busy")); }
        if original.autohide() { return Ok(Outcome::Unchanged); }
        let mut record = Record { version: 1, transaction,
            original: original.clone(), phase: Phase::Prepared };
        self.journal.save(&record)?;
        checkpoint("after_wal");
        let applied = self.backend.set_owned(&original, true, &record.transaction, false)?;
        checkpoint("after_set");
        if !owned(&record, &applied) || self.backend.read()? != applied {
            return Err(Error::new("readback"));
        }
        record.phase = Phase::Applied;
        self.journal.save(&record)?;
        Ok(Outcome::Previewing)
    }

    pub fn restore(&mut self) -> Result<Outcome, Error> {
        self.restore_checkpoint(|_| {})
    }

    pub fn restore_checkpoint(&mut self, mut checkpoint: impl FnMut(&str)) -> Result<Outcome, Error> {
        let Some(mut record) = self.journal.load()? else { return Ok(Outcome::NoPending); };
        validate(&record)?;
        if !self.backend.writable() { return Err(Error::new("read_only")); }
        let current = self.backend.read()?;
        if !current.supported { return Err(Error::new("unsupported")); }
        if current.epoch != record.original.epoch { return Err(Error::new("explorer_changed")); }
        // Durable proof of our completed restore covers a crash before clear().
        if current.restored.as_deref() == Some(&record.transaction)
            && current.bit_revision == record.original.bit_revision + 2
            && current.autohide() == record.original.autohide() && current.owner.is_none() {
            self.journal.clear()?;
            return Ok(Outcome::Restored);
        }
        // Prepared but never written: leave user/system flags untouched.
        if record.phase == Phase::Prepared && current.owner.is_none()
            && current.bit_revision == record.original.bit_revision
            && current.autohide() == record.original.autohide() {
            self.journal.clear()?;
            return Ok(Outcome::Unchanged);
        }
        if !owned(&record, &current) { return Err(Error::new("user_changed")); }
        record.phase = Phase::Restoring;
        self.journal.save(&record)?;
        let restored = self.backend.set_owned(&current, record.original.autohide(),
            &record.transaction, true)?;
        checkpoint("after_restore_set");
        if restored.autohide() != record.original.autohide()
            || restored.flags & !ABS_AUTOHIDE != current.flags & !ABS_AUTOHIDE
            || restored.owner.is_some()
            || restored.restored.as_deref() != Some(&record.transaction)
            || self.backend.read()? != restored { return Err(Error::new("readback")); }
        self.journal.clear()?;
        Ok(Outcome::Restored)
    }
}

fn owned(record: &Record, state: &Snapshot) -> bool {
    state.epoch == record.original.epoch && state.autohide()
        && state.owner.as_deref() == Some(&record.transaction)
        && state.bit_revision == record.original.bit_revision + 1
}

pub fn validate(record: &Record) -> Result<(), Error> {
    if record.version > 1 { return Err(Error::new("journal_future")); }
    if record.version != 1 || record.transaction.is_empty() || record.transaction.len() > 128
        || record.original.autohide() || record.original.owner.is_some()
        || !record.original.supported || record.original.bit_revision > u64::MAX - 2 {
        return Err(Error::new("journal_invalid"));
    }
    Ok(())
}
