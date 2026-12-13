use serde::{Deserialize, Serialize};

pub const NO_ICONS: u32 = 0x1000;
pub const MAX_RECORD_BYTES: usize = 16 * 1024;

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Target {
    pub session: u32,
    pub desktop: String,
    pub explorer_pid: u32,
    pub explorer_started: u64,
    pub shell_window: u64,
    pub view_window: u64,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Snapshot {
    pub target: Target,
    pub flags: u32,
    /// Conservative change witness. Native port uses the Explorer Advanced
    /// key's last-write FILETIME, read only; fixture uses a monotonic counter.
    pub witness: u64,
}
impl Snapshot {
    pub fn hidden(&self) -> bool {
        self.flags & NO_ICONS != 0
    }
}

/// Every method must operate on the current desktop only. `compare_set` must
/// re-observe and compare the complete expected snapshot before changing only
/// NO_ICONS, then verify the result. An error may mean an uncertain side effect.
/// Windows Shell has no atomic compare-and-set or externally visible revision.
pub trait ShellPort {
    fn snapshot(&self) -> Result<Snapshot, String>;
    /// Policy input is supplied only by the current native input Desktop, or
    /// by the explicit controlled-window adapter in its owned test Desktop.
    fn policy_observation(&self)->Result<(u32,u32,bool),String>{Err("策略输入端口未连接".into())}
    fn policy_hit(&self,_x:i32,_y:i32)->Result<bool,String>{Err("命中端口未连接".into())}
    fn recover_intent(&mut self,_record:&Record,_origin:&Snapshot,_prior:Option<u64>)->Result<bool,String>{Ok(false)}

    fn compare_set(&mut self, expected: &Snapshot, hidden: bool) -> Result<Snapshot, String>;
}
impl<T: ShellPort + ?Sized> ShellPort for Box<T> {
    fn policy_observation(&self)->Result<(u32,u32,bool),String>{(**self).policy_observation()}
    fn policy_hit(&self,x:i32,y:i32)->Result<bool,String>{(**self).policy_hit(x,y)}
    fn recover_intent(&mut self,r:&Record,o:&Snapshot,p:Option<u64>)->Result<bool,String>{(**self).recover_intent(r,o,p)}
    fn snapshot(&self) -> Result<Snapshot, String> {
        (**self).snapshot()
    }
    fn compare_set(&mut self, expected: &Snapshot, hidden: bool) -> Result<Snapshot, String> {
        (**self).compare_set(expected, hidden)
    }
}

/// Writers must hold exclusive profile ownership for this journal's lifetime.
/// `replace` compares the original bytes, writes/flushed a complete temp file,
/// then atomically replaces; failed/foreign/malformed input stays untouched.
pub trait Journal {
    fn load(&self) -> Result<Option<Vec<u8>>, String>;
    fn replace(&mut self, expected: &Option<Vec<u8>>, next: &[u8]) -> Result<(), String>;
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    Prepared,
    Applied,
    Released,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Record {
    pub before: Snapshot,
    pub applied: Option<Snapshot>,
    pub phase: Phase,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope {
    version: u32,
    record: Option<Record>,
}

fn decode(raw: &Option<Vec<u8>>) -> Result<Option<Record>, String> {
    let Some(bytes) = raw else {
        return Ok(None);
    };
    if bytes.len() > MAX_RECORD_BYTES {
        return Err("恢复记录过大，保留原文件".into());
    }
    let value: Envelope =
        serde_json::from_slice(bytes).map_err(|_| "恢复记录损坏或包含未知字段，保留原文件")?;
    if value.version != 1 {
        return Err("恢复记录版本不受支持，保留原文件".into());
    }
    if let Some(record) = &value.record {
        let t = &record.before.target;
        if t.desktop.is_empty()
            || t.desktop.len() > 512
            || t.explorer_pid == 0
            || t.explorer_started == 0
            || t.shell_window == 0
            || t.view_window == 0
        {
            return Err("恢复目标无效，保留原文件".into());
        }
        match (&record.phase, &record.applied) {
            (Phase::Prepared, None) => {}
            (Phase::Applied | Phase::Released, Some(after))
                if after.target == record.before.target
                    && after.hidden() != record.before.hidden()
                    && (after.flags ^ record.before.flags) == NO_ICONS => {}
            _ => return Err("恢复事务不完整，保留原文件".into()),
        }
    }
    Ok(value.record)
}

pub struct Session<P, J> {
    pub port: P,
    journal: J,
    raw: Option<Vec<u8>>,
    pub record: Option<Record>,
    pub blocked: Option<String>,
    /// Only a change initiated in this process may be undone on ordinary close.
    owned_live: bool,
    pub notice: String,
}
impl<P: ShellPort, J: Journal> Session<P, J> {
    pub fn open(port: P, journal: J) -> Result<Self, String> {
        let raw = journal.load()?;
        let (record, blocked) = match decode(&raw) {
            Ok(value) => (value, None),
            Err(error) => (None, Some(error)),
        };
        let notice = if blocked.is_some() {
            "记录只读；桌面状态保持不变"
        } else if record.is_some() {
            "发现旧事务；打开窗口不会恢复，请检查后明确点击恢复"
        } else {
            "点击隐藏或显示才改变桌面；关闭时按接管条件恢复"
        }
        .to_owned();
        Ok(Self {
            port,
            journal,
            raw,
            record,
            blocked,
            owned_live: false,
            notice,
        })
    }
    fn persist(&mut self, record: Option<Record>) -> Result<(), String> {
        let bytes = serde_json::to_vec_pretty(&Envelope {
            version: 1,
            record: record.clone(),
        })
        .map_err(|e| e.to_string())?;
        self.journal.replace(&self.raw, &bytes)?;
        self.raw = Some(bytes);
        self.record = record;
        Ok(())
    }
    fn writable(&self) -> Result<(), String> {
        match &self.blocked {
            Some(error) => Err(error.clone()),
            None => Ok(()),
        }
    }
    /// Read-only Shell observation. A witnessed external change irreversibly
    /// relinquishes this transaction; it is never reasserted by a timer.
    pub fn refresh(&mut self) -> Result<Snapshot, String> {
        let now = self.port.snapshot()?;
        if let Some(mut record) = self.record.clone() {
            if record.phase == Phase::Applied && record.applied.as_ref() != Some(&now) {
                let was_live = self.owned_live;
                self.owned_live = false;
                record.phase = Phase::Released;
                if was_live {
                    self.persist(Some(record))?;
                } else {
                    self.record = Some(record);
                }
                self.notice = "已观察到用户选择或 Explorer/视图变化，放弃自动恢复".into();
            }
        }
        Ok(now)
    }
    /// Explicit user action. No automatic startup application of a saved choice.
    pub fn set_hidden(&mut self, hidden: bool) -> Result<(), String> {
        self.writable()?;
        let now = self.refresh()?;
        if let Some(record) = &self.record {
            if record.phase == Phase::Prepared {
                return Err("上次事务停在准备阶段，结果不确定；保留记录并暂停修改".into());
            }
            if record.phase == Phase::Applied {
                if !self.owned_live {
                    return Err("请先明确恢复旧事务，再开始新的操作".into());
                }
                if hidden == now.hidden() {
                    return Ok(());
                }
                return self.restore();
            }
        }
        if now.hidden() == hidden {
            self.notice = "当前已是所选状态，未接管".into();
            return Ok(());
        }
        // Durable intent before Shell mutation. A crash here never causes an
        // unproven automatic rollback in another process.
        self.persist(Some(Record {
            before: now.clone(),
            applied: None,
            phase: Phase::Prepared,
        }))?;
        let after = self.port.compare_set(&now, hidden)?;
        if after.target != now.target
            || after.hidden() != hidden
            || (after.flags ^ now.flags) != NO_ICONS
        {
            return Err("Shell 结果发生冲突，保留准备记录".into());
        }
        self.persist(Some(Record {
            before: now,
            applied: Some(after),
            phase: Phase::Applied,
        }))?;
        self.owned_live = true;
        self.notice = "已更改；关闭时仅在目标和状态均保持本次设置时恢复".into();
        Ok(())
    }
    /// Explicit recovery, also usable after a crash/reopen. A stale/different
    /// target, flags or witness relinquishes ownership without a Shell write.
    pub fn restore(&mut self) -> Result<(), String> {
        self.writable()?;
        let now = self.refresh()?;
        let Some(record) = self.record.clone() else {
            return Ok(());
        };
        match record.phase {
            Phase::Prepared => {
                return Err("准备阶段事务无法证明已应用，保留记录，不自动恢复".into())
            }
            Phase::Released => {
                self.persist(None)?;
                self.notice = "保留当前桌面选择，旧事务已结束".into();
                return Ok(());
            }
            Phase::Applied => {}
        }
        if record.applied.as_ref() != Some(&now) {
            return Err("恢复条件已改变".into());
        }
        // Record restoration intent BEFORE restoring, too. A crash after the
        // setter cannot repeat a stale applied transaction on the next open.
        self.persist(Some(Record {
            before: now.clone(),
            applied: None,
            phase: Phase::Prepared,
        }))?;
        self.owned_live = false;
        let restored = self.port.compare_set(&now, record.before.hidden())?;
        if restored.target != now.target
            || restored.hidden() != record.before.hidden()
            || (restored.flags ^ now.flags) != NO_ICONS
        {
            return Err("恢复后验证冲突，保留事务".into());
        }
        self.persist(None)?;
        self.notice = "已恢复接管前状态".into();
        Ok(())
    }
    pub fn close(&mut self) -> Result<(), String> {
        if self.owned_live {
            self.restore()?;
        }
        Ok(())
    }
    pub(crate) fn clear_proven_prepared(&mut self)->Result<(),String>{
        self.writable()?;
        if self.record.as_ref().is_some_and(|r|r.phase==Phase::Prepared){self.persist(None)?;}
        Ok(())
    }
    pub fn can_set(&self) -> bool {
        self.blocked.is_none()
            && self
                .record
                .as_ref()
                .is_none_or(|r| r.phase == Phase::Released || self.owned_live)
    }
    pub fn can_restore(&self) -> bool {
        self.blocked.is_none()
            && self
                .record
                .as_ref()
                .is_some_and(|r| r.phase != Phase::Prepared)
    }
}

#[derive(Clone, Default)]
pub struct MemoryJournal {
    pub bytes: std::rc::Rc<std::cell::RefCell<Option<Vec<u8>>>>,
    pub fail: std::rc::Rc<std::cell::Cell<bool>>,
    pub writes: std::rc::Rc<std::cell::Cell<usize>>,
    pub fail_on_write: std::rc::Rc<std::cell::Cell<Option<usize>>>,
}
impl Journal for MemoryJournal {
    fn load(&self) -> Result<Option<Vec<u8>>, String> {
        Ok(self.bytes.borrow().clone())
    }
    fn replace(&mut self, expected: &Option<Vec<u8>>, next: &[u8]) -> Result<(), String> {
        if self.fail.get() || self.fail_on_write.get() == Some(self.writes.get() + 1) {
            return Err("injected journal failure".into());
        }
        if &*self.bytes.borrow() != expected {
            return Err("journal changed by another writer".into());
        }
        *self.bytes.borrow_mut() = Some(next.to_vec());
        self.writes.set(self.writes.get() + 1);
        Ok(())
    }
}
