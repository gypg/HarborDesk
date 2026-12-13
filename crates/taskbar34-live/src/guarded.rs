//! The same guard/confirmation code is used by NativeAppBar and injected APIs.
use crate::core::AUTOHIDE;
use crate::{Error, Shell, Snapshot};

pub trait AppBar: Send + 'static {
    fn snapshot(&mut self) -> Result<Snapshot, Error>;
    /// Final full-snapshot check and setter, on this serialized worker only.
    fn set_flags(&mut self, expected: &Snapshot, flags: u32) -> Result<(), Error>;
    fn setter_calls(&self) -> u64;
    fn wait(&mut self) {
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    fn injected(&self) -> bool {
        false
    }
}
pub struct Guarded<A: AppBar> {
    pub api: A,
}
impl<A: AppBar> Guarded<A> {
    pub fn new(api: A) -> Self {
        Self { api }
    }
}
impl<A: AppBar> Shell for Guarded<A> {
    fn read(&mut self) -> Result<Snapshot, Error> {
        self.api.snapshot()
    }
    fn setter_calls(&self) -> u64 {
        self.api.setter_calls()
    }
    fn injected(&self) -> bool {
        self.api.injected()
    }
    fn write_auto(&mut self, expected: &Snapshot, value: bool) -> Result<Snapshot, Error> {
        let latest = self.api.snapshot()?;
        if latest.identity != expected.identity {
            return Err(Error::new("explorer_changed"));
        }
        if latest.autohide() != expected.autohide() {
            return Err(Error::new("user_changed"));
        }
        let flags = (latest.flags & !AUTOHIDE) | u32::from(value);
        // The adapter checks again. The public API has no atomic CAS; see README.
        self.api.set_flags(&latest, flags)?;
        for i in 0..21 {
            let state = self.api.snapshot()?;
            if state.identity != expected.identity {
                return Err(Error::new("explorer_changed"));
            }
            if state.autohide() == value {
                return Ok(state);
            }
            if i < 20 {
                self.api.wait();
            }
        }
        Err(Error::new("confirmation_timeout"))
    }
}
