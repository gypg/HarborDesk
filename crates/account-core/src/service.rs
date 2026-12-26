pub use crate::api::Profile;
use crate::{
    api::{Api, Engagement, Tokens},
    config::Config,
    protocol::{self, Transaction},
    storage::{Quota, Store},
    Error, Result,
};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum Status {
    SignedOut,
    Restoring,
    Authorizing,
    SignedIn,
    Expired,
    SigningOut,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Snapshot {
    pub version: u32,
    pub revision: u64,
    pub status: Status,
    pub busy: bool,
    pub profile: Option<Profile>,
    pub error: Option<Error>,
    pub retry_at: Option<i64>,
    pub access_expires_at: Option<i64>,
    pub clock_skew_seconds: i64,
    pub qualification: String,
}
pub struct Account {
    pub store: Store,
    pub api: Api,
    snapshot: Snapshot,
    epoch: u64,
    tokens: Option<Tokens>,
    transaction: Option<Transaction>,
    failures: u32,
    last_device: i64,
}
impl Account {
    pub fn new(config: Config, store: Store) -> Result<Self> {
        let api = Api::new(config)?;
        let qualification = api.qualification().into();
        Ok(Self {
            store,
            api,
            snapshot: Snapshot {
                version: 1,
                revision: 0,
                status: Status::SignedOut,
                busy: false,
                profile: None,
                error: None,
                retry_at: None,
                access_expires_at: None,
                clock_skew_seconds: 0,
                qualification,
            },
            epoch: 0,
            tokens: None,
            transaction: None,
            failures: 0,
            last_device: 0,
        })
    }
    pub fn snapshot(&self) -> Snapshot {
        self.snapshot.clone()
    }
    fn reset_private(&mut self) {
        self.tokens = None;
        self.transaction = None;
        self.snapshot.profile = None;
        self.snapshot.access_expires_at = None;
        self.snapshot.retry_at = None;
        self.failures = 0;
    }
    fn completed<T>(&mut self, result: Result<T>, now: i64) -> Result<T> {
        self.snapshot.busy = false;
        self.snapshot.clock_skew_seconds = self.api.clock_skew();
        self.snapshot.revision += 1;
        let effective_now = self.api.calibrated_now(now);
        match &result {
            Ok(_) => {
                self.snapshot.error = None;
                self.snapshot.retry_at = None;
                self.failures = 0;
            }
            Err(e) => {
                self.snapshot.error = Some(*e);
                if self
                    .tokens
                    .as_ref()
                    .is_some_and(|t| effective_now >= t.expires)
                {
                    self.snapshot.status = Status::Expired;
                }
                if e.invalidates_identity() || *e == Error::StorageFailed {
                    self.reset_private();
                    self.snapshot.status = if matches!(e, Error::TokenExpired | Error::AuthRequired)
                    {
                        Status::Expired
                    } else {
                        Status::SignedOut
                    };
                    if let Err(clear) = self.store.clear_if(self.epoch) {
                        if clear != Error::ConcurrentChange {
                            self.snapshot.error = Some(clear)
                        }
                    }
                } else if *e == Error::ConcurrentChange {
                    self.reset_private();
                    self.snapshot.status = Status::SignedOut;
                } else if e.transient() {
                    self.failures = (self.failures + 1).min(7);
                    self.snapshot.retry_at = Some(now + (5i64 << (self.failures - 1)).min(300));
                }
                if self.snapshot.status == Status::Restoring {
                    self.snapshot.status = Status::SignedOut;
                }
            }
        }
        result
    }
    pub fn begin_login(&mut self, now: i64) -> Result<String> {
        let result = (|| {
            self.api.config.validate()?;
            let (t, url) = Transaction::begin(&self.api.config, now)?;
            self.epoch = self.store.begin()?;
            self.reset_private();
            self.transaction = Some(t);
            self.snapshot.status = Status::Authorizing;
            self.snapshot.busy = false;
            self.snapshot.error = None;
            self.snapshot.retry_at = None;
            Ok(url)
        })();
        self.completed(result, now)
    }
    pub fn callback(&mut self, uri: &str, now: i64) -> Result<()> {
        let result = (|| {
            let grant = self
                .transaction
                .as_mut()
                .ok_or(Error::CallbackInactive)?
                .complete(&self.api.config, uri, now)?;
            self.transaction = None;
            self.snapshot.busy = true;
            let _exchange = self.store.exchange_lock()?;
            if self.store.load()?.0 != self.epoch {
                return Err(Error::ConcurrentChange);
            }
            let t = self.api.exchange(Some(&grant), None, now)?;
            let profile = self.api.identity_at(&t, &self.store, true, now)?;
            self.store.commit(self.epoch, &t.credentials)?;
            self.accept(t, profile, now);
            Ok(())
        })();
        if result
            .as_ref()
            .is_err_and(|e| matches!(e, Error::CallbackExpired | Error::AuthorizationDenied))
        {
            self.transaction = None;
            self.snapshot.status = Status::SignedOut;
        } else if result.is_err()
            && self.transaction.is_none()
            && self.snapshot.status == Status::Authorizing
        {
            self.snapshot.status = Status::SignedOut;
        }
        self.completed(result, now)
    }
    fn accept(&mut self, t: Tokens, p: Profile, now: i64) {
        let _ = self.store.record_verified_login(self.epoch, t.expires.saturating_sub(self.api.clock_skew()));
        self.snapshot.status = Status::SignedIn;
        self.snapshot.profile = Some(p);
        self.snapshot.access_expires_at = Some(t.expires);
        self.tokens = Some(t);
        self.last_device = now;
    }
    fn rotate(&mut self, now: i64) -> Result<()> {
        let exchange = self.store.exchange_lock()?;
        let (epoch, retained) = self.store.load()?;
        let retained = retained.ok_or(Error::AuthRequired)?;
        if self.epoch != epoch {
            return Err(Error::ConcurrentChange);
        }
        if self
            .tokens
            .as_ref()
            .is_some_and(|t| t.credentials.subject != retained.subject)
        {
            return Err(Error::InvalidToken);
        }
        let t = self.api.exchange(None, Some(&retained), now)?;
        // R1 is committed before userinfo/device/profile. Those endpoints may fail independently.
        self.store.commit(epoch, &t.credentials)?;
        self.snapshot.access_expires_at = Some(t.expires);
        self.tokens = Some(t);
        let t = self.tokens.as_ref().unwrap();
        let p = self.api.identity_at(t, &self.store, false, now)?;
        if self.store.load()?.0 != epoch {
            return Err(Error::ConcurrentChange);
        }
        let _ = self.store.record_verified_login(epoch, t.expires.saturating_sub(self.api.clock_skew()));
        drop(exchange);
        self.snapshot.status = Status::SignedIn;
        self.snapshot.profile = Some(p);
        self.last_device = now;
        Ok(())
    }
    pub fn restore(&mut self, now: i64) -> Result<()> {
        self.snapshot.status = Status::Restoring;
        self.snapshot.busy = true;
        let result = (|| {
            let (epoch, c) = self.store.load()?;
            self.epoch = epoch;
            if c.is_none() {
                self.reset_private();
                self.snapshot.status = Status::SignedOut;
                return Ok(());
            }
            self.rotate(now)
        })();
        self.completed(result, now)
    }
    pub fn refresh(&mut self, now: i64) -> Result<()> {
        self.snapshot.busy = true;
        let result = self.rotate(now);
        self.completed(result, now)
    }
    pub fn logout(&mut self) -> Result<()> {
        self.snapshot.status = Status::SigningOut;
        self.reset_private();
        let result = self.store.clear().map(|epoch| {
            self.epoch = epoch;
        });
        self.snapshot.status = Status::SignedOut;
        self.snapshot.retry_at = None;
        self.snapshot.busy = false;
        self.snapshot.revision += 1;
        self.snapshot.error = Some(result.as_ref().err().copied().unwrap_or(Error::LocalLogout));
        result
    }
    pub fn cancel_login(&mut self) -> Result<()> {
        self.logout()?;
        self.snapshot.error = Some(Error::Cancelled);
        Ok(())
    }
    fn ensure(&mut self, now: i64) -> Result<()> {
        if self.store.load()?.0 != self.epoch {
            return Err(Error::ConcurrentChange);
        }
        let effective_now = self.api.calibrated_now(now);
        if self.tokens.as_ref().ok_or(Error::AuthRequired)?.expires <= effective_now + 60 {
            self.rotate(now)?
        }
        Ok(())
    }
    fn protected<T>(
        &mut self,
        now: i64,
        mut action: impl FnMut(&Api, &Tokens) -> Result<T>,
    ) -> Result<T> {
        let result = (|| {
            self.ensure(now)?;
            let first = action(&self.api, self.tokens.as_ref().unwrap());
            let value = if matches!(first, Err(Error::AuthRequired)) {
                self.rotate(now)?;
                action(&self.api, self.tokens.as_ref().unwrap())
            } else {
                first
            }?;
            if self.store.load()?.0 != self.epoch {
                return Err(Error::ConcurrentChange);
            }
            Ok(value)
        })();
        self.completed(result, now)
    }
    pub fn check_device(&mut self, now: i64) -> Result<()> {
        let store = self.store.clone();
        let r = self.protected(now, |api, t| api.device_at(&t.access, &store, false, now));
        self.last_device = now;
        r
    }
    pub fn update_name(&mut self, name: &str, now: i64) -> Result<()> {
        let name = protocol::normalize_name(name)?;
        let p = self.protected(now, |api, t| api.update_name_at(t, &name, now))?;
        self.snapshot.profile = Some(p);
        self.snapshot.revision += 1;
        Ok(())
    }
    pub fn upload_avatar(&mut self, bytes: Vec<u8>, now: i64) -> Result<()> {
        let p = self.protected(now, |api, t| api.upload_avatar_at(t, bytes.clone(), now))?;
        self.snapshot.profile = Some(p);
        self.snapshot.revision += 1;
        Ok(())
    }
    pub fn stats(&mut self, id: &str, liked: Option<bool>, now: i64) -> Result<Engagement> {
        if self.tokens.is_some() {
            self.protected(now, |api, t| api.engagement_at(id, liked, &t.access, now))
        } else {
            let result = self.api.engagement_at(id, liked, "", now);
            self.completed(result, now)
        }
    }
    pub fn quota(&self) -> Result<Quota> {
        self.store.quota()
    }
    pub fn authorize_download(&mut self, id: &str, source: &str, now: i64) -> Result<()> {
        let result = (|| {
            if self.tokens.is_some() {
                self.ensure(now)?
            }
            let subject = self
                .tokens
                .as_ref()
                .map(|t| t.credentials.subject.as_str())
                .unwrap_or("");
            let effective_now = self.api.calibrated_now(now);
            let reservation = self.store.reserve(
                (effective_now + 28800) / 86400,
                subject,
                self.api.config.guest_total_limit,
            )?;
            let store = self.store.clone();
            let result = if self.tokens.is_some() {
                self.protected(now, |api, t| api.grant_at(id, source, &t.access, &store, now))
            } else {
                self.api.grant_at(id, source, "", &self.store, now)
            };
            match result {
                Ok(()) => self.store.finish(&reservation, false),
                Err(e) => {
                    self.store.finish(&reservation, true)?;
                    Err(e)
                }
            }
        })();
        self.completed(result, now)
    }
    pub fn tick(&mut self, now: i64) -> Result<()> {
        if self.transaction.as_ref().is_some_and(|t| t.expired(now)) {
            self.transaction = None;
            self.snapshot.status = Status::SignedOut;
            return self.completed(Err(Error::CallbackExpired), now);
        }
        let effective_now = self.api.calibrated_now(now);
        if self.snapshot.status == Status::SignedIn
            && self
                .tokens
                .as_ref()
                .is_some_and(|t| effective_now >= t.expires)
        {
            self.snapshot.status = Status::Expired;
            self.snapshot.revision += 1;
        }
        if let Some(retry) = self.snapshot.retry_at {
            if self.transaction.is_none() {
                if now < retry {
                    return Ok(());
                }
                return if self.tokens.is_some() {
                    self.refresh(now)
                } else {
                    self.restore(now)
                };
            }
        }
        if matches!(self.snapshot.status, Status::SignedIn | Status::Expired) {
            if self
                .tokens
                .as_ref()
                .is_some_and(|t| effective_now + 60 >= t.expires)
            {
                return self.refresh(now);
            }
            if now - self.last_device >= 60 {
                return self.check_device(now);
            }
        }
        Ok(())
    }
}
