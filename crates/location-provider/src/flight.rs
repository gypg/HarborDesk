//! Process-wide admission for one platform read; no OS location API here.
//!
//! A location attempt is owned by the UI thread for its whole life. The only
//! cross-thread state is this flag: a second attempt (from any thread) is
//! refused instead of racing a second `RequestAccessAsync`.
use crate::error::Error;
use std::sync::atomic::{AtomicBool, Ordering};

pub(crate) struct SingleFlight(AtomicBool);

/// Releases the slot exactly once, including when a session is dropped after a
/// failure or is cancelled by closing the window. Panic-safe by construction.
pub(crate) struct Claim(&'static AtomicBool);

impl Drop for Claim {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

impl SingleFlight {
    pub(crate) const fn new() -> Self {
        Self(AtomicBool::new(false))
    }

    /// Takes the only slot. The caller keeps the returned [`Claim`] alive for
    /// as long as any COM object from that attempt exists.
    pub(crate) fn claim(&'static self) -> Result<Claim, Error> {
        self.0
            .compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed)
            .map(|_| Claim(&self.0))
            .map_err(|_| Error::Busy)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn second_claim_is_busy_until_the_first_is_dropped() {
        static GATE: SingleFlight = SingleFlight::new();
        let first = GATE.claim().expect("first claim");
        assert!(matches!(GATE.claim(), Err(Error::Busy)));
        drop(first);
        assert!(GATE.claim().is_ok());
    }

    #[test]
    fn claim_is_released_even_when_the_owner_panics() {
        static GATE: SingleFlight = SingleFlight::new();
        let outcome = std::panic::catch_unwind(|| {
            let _claim = GATE.claim().expect("first claim");
            panic!("simulated UI thread unwind");
        });
        assert!(outcome.is_err());
        assert!(GATE.claim().is_ok(), "slot must not leak after unwind");
    }
}
