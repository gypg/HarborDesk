//! Durable outbox in the SAME locked/atomic document as the task claim.
//! A lease is an attempt, never an acknowledgement. Only a successfully
//! presented native notification may ACK its token. No user task is completed.
use super::*;

pub const DELIVERY_SOURCE: &str = "tasks";
pub const LEASE_MS: i64 = 5_000;
const MAX_DELIVERIES: usize = 20_000;

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeliveryKey {
    pub task_id: String,
    /// Authored revision before claiming; stable across delivery retries.
    pub revision: u64,
    /// `once` or the exact recurring YYYY-MM-DD occurrence.
    pub occurrence: String,
    pub scheduled_at_ms: i64,
    /// Rule revision when this exact occurrence was first published. Editing
    /// another occurrence's exception must not replay this committed ACK.
    pub rule_revision: u64,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Delivery {
    pub key: DeliveryKey,
    pub task_revision: u64,
    pub acknowledged: bool,
    pub lease: Option<Lease>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Lease {
    pub token: String,
    pub at_ms: i64,
}

/// Produced by the series adapter while holding its own rule lock. The core
/// rechecks the source row revision inside the task lock before any commit.
#[derive(Clone, Debug)]
pub struct Occurrence {
    pub task_id: String,
    pub task_revision: u64,
    pub rule_revision: u64,
    pub date: CivilDate,
    pub scheduled_at_ms: i64,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DeliveryAttempt {
    pub key: DeliveryKey,
    pub token: String,
    pub notice: ReminderNotice,
}

pub(super) fn validate(rows: &[Delivery]) -> Result<(), Error> {
    if rows.len() > MAX_DELIVERIES {
        return Err(Error::LimitExceeded);
    }
    let mut keys = HashSet::new();
    for d in rows {
        let k = &d.key;
        if !valid_id(&k.task_id)
            || k.revision == 0
            || d.task_revision == 0
            || k.scheduled_at_ms < 0
            || (k.occurrence != "once" && k.occurrence.parse::<CivilDate>().is_err())
            || (k.occurrence == "once") != (k.rule_revision == 0)
            || d.lease
                .as_ref()
                .is_some_and(|l| !valid_id(&l.token) || l.at_ms < 0)
            || (d.acknowledged && d.lease.is_some())
            || !keys.insert((
                k.task_id.as_str(),
                k.revision,
                k.occurrence.as_str(),
                k.scheduled_at_ms,
                k.rule_revision,
            ))
        {
            return Err(Error::CorruptStore);
        }
    }
    Ok(())
}

fn live<'a>(tasks: &'a [Task], d: &Delivery) -> Option<&'a Task> {
    tasks.iter().find(|t| {
        t.id == d.key.task_id
            && t.revision == d.task_revision
            && !t.deleted
            && !t.completed
            && t.fields.reminder_at_ms.is_some()
    })
}

fn notice(t: &Task, key: &DeliveryKey) -> ReminderNotice {
    ReminderNotice {
        task_id: t.id.clone(),
        title: t.fields.title.clone(),
        notes: t.fields.notes.clone(),
        due_date: if key.occurrence == "once" {
            t.fields.due_date
        } else {
            key.occurrence.parse().ok()
        },
        scheduled_at_ms: key.scheduled_at_ms,
        revision: key.revision,
    }
}

impl Store {
    /// Claim once and persist retryable delivery atomically, including recurring
    /// occurrences. `recurring` excludes anchors from one-shot claiming.
    pub fn publish_due(
        &self,
        now: i64,
        occurrences: &[Occurrence],
        recurring: &[String],
    ) -> Result<ReminderBatch, Error> {
        self.publish_due_inner(now, occurrences, recurring, true)
    }
    pub(crate) fn publish_due_inner(
        &self,
        now: i64,
        occurrences: &[Occurrence],
        recurring: &[String],
        authoritative: bool,
    ) -> Result<ReminderBatch, Error> {
        if now < 0 {
            return Err(Error::InvalidInput);
        }
        if !self.data_path().exists() {
            return Ok(ReminderBatch {
                claimed_at_ms: now,
                items: vec![],
            });
        }
        let _lock = StoreLock::acquire(&self.lock_path())?;
        let mut doc = self.read_document()?;
        let before = doc.deliveries.clone();
        // Pending edited one-shot notices are rearmed with the new revision;
        // already acknowledged notices keep the original claimed marker.
        for t in &mut doc.tasks {
            if !t.deleted
                && !t.completed
                && before.iter().any(|d| {
                    !d.acknowledged
                        && d.key.occurrence == "once"
                        && d.key.task_id == t.id
                        && d.task_revision != t.revision
                })
            {
                t.reminder_claimed_at_ms = None;
            }
        }
        doc.deliveries.retain(|d| {
            live(&doc.tasks, d).is_some()
                && if d.key.occurrence == "once" {
                    !recurring.contains(&d.key.task_id)
                } else if recurring.contains(&d.key.task_id) {
                    occurrences.iter().any(|o| {
                        o.task_id == d.key.task_id
                            && o.task_revision == d.task_revision
                            && o.date.to_string() == d.key.occurrence
                            && o.scheduled_at_ms == d.key.scheduled_at_ms
                    })
                } else {
                    !authoritative
                }
        });
        let mut items = vec![];
        for t in &mut doc.tasks {
            if t.deleted
                || t.completed
                || t.reminder_claimed_at_ms.is_some()
                || recurring.contains(&t.id)
            {
                continue;
            }
            let Some(at) = t.fields.reminder_at_ms.filter(|at| *at <= now) else {
                continue;
            };
            let key = DeliveryKey {
                task_id: t.id.clone(),
                revision: t.revision,
                occurrence: "once".into(),
                scheduled_at_ms: at,
                rule_revision: 0,
            };
            items.push(notice(t, &key));
            bump_revision(t)?;
            t.reminder_claimed_at_ms = Some(now);
            doc.deliveries.push(Delivery {
                key,
                task_revision: t.revision,
                acknowledged: false,
                lease: None,
            });
        }
        for o in occurrences.iter().filter(|o| o.scheduled_at_ms <= now) {
            let Some(t) = doc.tasks.iter().find(|t| {
                t.id == o.task_id
                    && t.revision == o.task_revision
                    && !t.deleted
                    && !t.completed
                    && t.fields.reminder_at_ms.is_some()
            }) else {
                continue;
            };
            if doc.deliveries.iter().any(|d| {
                d.key.task_id == t.id
                    && d.task_revision == t.revision
                    && d.key.occurrence == o.date.to_string()
                    && d.key.scheduled_at_ms == o.scheduled_at_ms
            }) {
                continue;
            }
            let key = DeliveryKey {
                task_id: t.id.clone(),
                revision: t.revision,
                occurrence: o.date.to_string(),
                scheduled_at_ms: o.scheduled_at_ms,
                rule_revision: o.rule_revision,
            };
            if doc.deliveries.iter().any(|d| d.key == key) {
                continue;
            }
            items.push(notice(t, &key));
            doc.deliveries.push(Delivery {
                key,
                task_revision: t.revision,
                acknowledged: false,
                lease: None,
            });
        }
        items.sort_by(|a, b| (a.scheduled_at_ms, &a.task_id).cmp(&(b.scheduled_at_ms, &b.task_id)));
        if !items.is_empty() || before != doc.deliveries {
            if !doc.deliveries.is_empty() {
                doc.version = DELIVERY_STORE_VERSION;
            }
            doc.validate()?;
            self.write_document(&doc)?;
        }
        Ok(ReminderBatch {
            claimed_at_ms: now,
            items,
        })
    }

    /// Read-only inspection; never creates an absent profile.
    pub fn deliveries(&self) -> Result<Vec<Delivery>, Error> {
        Ok(self.read_document()?.deliveries)
    }

    pub fn complete_acknowledged<Failure: From<Error>>(
        &self,
        key: &DeliveryKey,
        complete_occurrence: impl FnOnce(&Task, CivilDate) -> Result<(), Failure>,
    ) -> Result<bool, Failure> {
        let _lock = StoreLock::acquire(&self.lock_path())?;
        let mut document = self.read_document()?;
        let Some(task) = document.deliveries.iter()
            .find(|row| row.acknowledged && row.key == *key)
            .and_then(|row| live(&document.tasks, row))
        else {
            return Ok(false);
        };
        if key.occurrence == "once" {
            let task = find_active_mut(&mut document, &key.task_id)?;
            bump_revision(task)?;
            task.completed = true;
            document.deliveries.retain(|row| row.key.task_id != key.task_id);
            document.validate()?;
            self.write_document(&document)?;
        } else {
            complete_occurrence(task, key.occurrence.parse::<CivilDate>()?)?;
        }
        Ok(true)
    }

    /// Read-only rollback export for a stopped host. Retains every task UUID,
    /// revision, field, completion and claimed marker. Delivery/ACK metadata is
    /// a v3 capability; keep the original v3 bytes alongside this v1 snapshot
    /// when switching to an older executable and back.
    pub fn legacy_snapshot(&self) -> Result<Vec<u8>, Error> {
        if !self.data_path().exists() {
            return serde_json::to_vec_pretty(&Document::default())
                .map_err(|_| Error::CorruptStore);
        }
        let _lock = StoreLock::acquire(&self.lock_path())?;
        let mut doc = self.read_document()?;
        doc.deliveries.clear();
        doc.version = STORE_VERSION;
        serde_json::to_vec_pretty(&doc).map_err(|_| Error::CorruptStore)
    }

    /// Reserve one pending delivery. Backward/forward clock changes recover an
    /// expired attempt; committed ACKs never depend on wall-clock comparisons.
    pub fn lease_delivery(&self, source: &str, now: i64) -> Result<Option<DeliveryAttempt>, Error> {
        if source != DELIVERY_SOURCE || now < 0 {
            return Err(Error::InvalidInput);
        }
        if !self.data_path().exists() {
            return Ok(None);
        }
        let _lock = StoreLock::acquire(&self.lock_path())?;
        let mut doc = self.read_document()?;
        let next = doc
            .deliveries
            .iter()
            .enumerate()
            .filter(|(_, d)| {
                !d.acknowledged
                    && live(&doc.tasks, d).is_some()
                    && d.key.scheduled_at_ms <= now
                    && d.lease
                        .as_ref()
                        .is_none_or(|l| now < l.at_ms || now.saturating_sub(l.at_ms) >= LEASE_MS)
            })
            .min_by_key(|(_, d)| (d.key.scheduled_at_ms, &d.key.task_id))
            .map(|(i, _)| i);
        let Some(i) = next else {
            return Ok(None);
        };
        let token = new_id()?;
        let d = &mut doc.deliveries[i];
        d.lease = Some(Lease {
            token: token.clone(),
            at_ms: now,
        });
        let key = d.key.clone();
        let n = notice(live(&doc.tasks, d).ok_or(Error::NotFound)?, &key);
        self.write_document(&doc)?;
        Ok(Some(DeliveryAttempt {
            key,
            token,
            notice: n,
        }))
    }

    pub fn ack_delivery(&self, source: &str, attempt: &DeliveryAttempt) -> Result<bool, Error> {
        if source != DELIVERY_SOURCE {
            return Err(Error::InvalidInput);
        }
        let _lock = StoreLock::acquire(&self.lock_path())?;
        let mut doc = self.read_document()?;
        let Some(i) = doc.deliveries.iter().position(|d| d.key == attempt.key) else {
            return Ok(false);
        };
        if live(&doc.tasks, &doc.deliveries[i]).is_none() {
            return Ok(false);
        }
        let d = &mut doc.deliveries[i];
        if d.acknowledged {
            return Ok(true);
        }
        if d.lease.as_ref().is_none_or(|l| l.token != attempt.token) {
            return Ok(false);
        }
        d.acknowledged = true;
        d.lease = None;
        self.write_document(&doc)?;
        Ok(true)
    }
}
