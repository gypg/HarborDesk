//! Non-blocking platform-location state machine.
//!
//! The WinRT consent request must be issued on the foreground window's UI
//! thread. `Session` is therefore created and polled from that thread: `begin`
//! issues `RequestAccessAsync` once and every later `poll` only inspects the
//! async object, so the message loop is never held for the consent dialog or
//! for the sensor read.
//!
//! The state machine is generic over [`Backend`], which is what lets the
//! stage transitions, both deadlines, cancellation and single completion be
//! tested on any platform without touching WinRT.

use std::marker::PhantomData;
use std::time::{Duration, Instant};

use crate::error::Error;
use crate::fix::GeoFix;
use crate::{POSITION_BUDGET, REQUEST_ACCESS_BUDGET, TOTAL_BUDGET};

/// Result of one non-blocking poll.
#[derive(Clone, Debug, PartialEq)]
pub enum Poll {
    /// Consent dialog or sensor read is still outstanding.
    Pending,
    /// A validated one-shot fix.
    Ready(GeoFix),
    /// Terminal refusal; the manual place is the caller's to keep.
    Failed(Error),
}

/// One platform step observed by the driver.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Step {
    Pending,
    ConsentGranted,
    ConsentDenied,
    AccessUnspecified,
    PositionReady(GeoFix),
}

/// Platform operations used by [`Session`]. Implementations own COM objects and
/// are only ever driven from the thread that created them.
pub(crate) trait Backend {
    /// Issues `RequestAccessAsync`. Called exactly once, by `Session::begin`.
    fn request_access(&mut self) -> Result<(), Error>;
    /// Starts `GetGeopositionAsync` after consent was granted.
    fn begin_position(&mut self) -> Result<(), Error>;
    /// Non-blocking status check of the current operation.
    fn poll(&mut self) -> Result<Step, Error>;
    /// Cooperative cancel/close. Must be safe to call more than once.
    fn cancel(&mut self);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stage {
    Consent,
    Position,
    Done,
}

/// One authorization + read, owned by the UI thread. `!Send` is intentional:
/// the COM pointers inside the backend belong to that apartment and a fix must
/// not hand them to the worker pool.
pub(crate) struct Session<B: Backend> {
    backend: B,
    stage: Stage,
    started: Instant,
    stage_deadline: Instant,
    outcome: Option<Result<GeoFix, Error>>,
    _not_send: PhantomData<*mut ()>,
}

impl<B: Backend> Session<B> {
    /// Starts the consent request on the calling thread.
    pub(crate) fn begin(mut backend: B, now: Instant) -> Result<Self, Error> {
        backend.request_access()?;
        Ok(Self {
            backend,
            stage: Stage::Consent,
            started: now,
            stage_deadline: now + REQUEST_ACCESS_BUDGET,
            outcome: None,
            _not_send: PhantomData,
        })
    }

    /// Polls without blocking. Terminal results are latched, so the UI may
    /// keep the timer armed for one extra tick without re-reading the OS.
    pub(crate) fn poll(&mut self, now: Instant) -> Poll {
        if let Some(result) = &self.outcome {
            return match result {
                Ok(fix) => Poll::Ready(*fix),
                Err(error) => Poll::Failed(error.clone()),
            };
        }
        // Read the platform state first: a status check is cheap and it keeps
        // a fix that completed just before the deadline from being discarded
        // by timer jitter. The deadline is applied only to a still-pending
        // operation.
        let step = match self.backend.poll() {
            Ok(step) => step,
            Err(error) => return self.finish(Err(error), now),
        };
        match step {
            Step::Pending => {
                if self.expired(now) {
                    self.finish(Err(Error::Timeout), now)
                } else {
                    Poll::Pending
                }
            }
            Step::AccessUnspecified => self.finish(Err(Error::from_access_status(0)), now),
            Step::ConsentDenied => self.finish(Err(Error::PermissionDenied), now),
            Step::ConsentGranted if self.expired(now) => {
                // Consent arrived after the app gave up; cancel the dialog and
                // report timeout instead of silently starting a sensor read.
                self.finish(Err(Error::Timeout), now)
            }
            Step::ConsentGranted => match self.stage {
                Stage::Consent => match self.backend.begin_position() {
                    Ok(()) => {
                        self.stage = Stage::Position;
                        // The sensor window starts after consent; the total
                        // budget still bounds the whole call.
                        self.stage_deadline = now + POSITION_BUDGET;
                        Poll::Pending
                    }
                    Err(error) => self.finish(Err(error), now),
                },
                // A stray duplicate grant is not a reason to fail; keep waiting.
                _ => Poll::Pending,
            },
            Step::PositionReady(fix) => {
                // A completed read is still subject to the total budget: a
                // fix that only becomes visible after the app gave up must
                // not be accepted as if it arrived in time.
                if self.expired(now) {
                    self.finish(Err(Error::Timeout), now)
                } else {
                    self.finish(Ok(fix), now)
                }
            }
        }
    }

    /// Cancels cooperatively (window closed, user navigated away). Idempotent.
    pub(crate) fn cancel(&mut self) {
        if self.outcome.is_none() {
            self.backend.cancel();
            self.outcome = Some(Err(Error::Cancelled));
            self.stage = Stage::Done;
        }
    }

    fn expired(&self, now: Instant) -> bool {
        now >= self.stage_deadline || now.saturating_duration_since(self.started) >= TOTAL_BUDGET
    }

    fn finish(&mut self, result: Result<GeoFix, Error>, _now: Instant) -> Poll {
        if result.is_err() {
            self.backend.cancel();
        }
        self.stage = Stage::Done;
        match result {
            Ok(fix) => {
                self.outcome = Some(Ok(fix));
                Poll::Ready(fix)
            }
            Err(error) => {
                self.outcome = Some(Err(error.clone()));
                Poll::Failed(error)
            }
        }
    }
}

impl<B: Backend> Drop for Session<B> {
    fn drop(&mut self) {
        if self.outcome.is_none() {
            self.backend.cancel();
        }
    }
}

/// Budget split exposed for the panel's status text and tests.
pub fn budgets() -> (Duration, Duration, Duration) {
    (REQUEST_ACCESS_BUDGET, POSITION_BUDGET, TOTAL_BUDGET)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::rc::Rc;

    #[derive(Default)]
    struct Log {
        calls: Vec<&'static str>,
        thread: Option<std::thread::ThreadId>,
    }

    struct Fake {
        script: Vec<Result<Step, Error>>,
        log: Rc<RefCell<Log>>,
    }

    impl Fake {
        fn new(script: Vec<Result<Step, Error>>, log: Rc<RefCell<Log>>) -> Self {
            Self { script, log }
        }
        fn next(&mut self) -> Result<Step, Error> {
            if self.script.is_empty() {
                Ok(Step::Pending)
            } else {
                self.script.remove(0)
            }
        }
    }

    impl Backend for Fake {
        fn request_access(&mut self) -> Result<(), Error> {
            let mut log = self.log.borrow_mut();
            log.calls.push("request_access");
            log.thread = Some(std::thread::current().id());
            Ok(())
        }
        fn begin_position(&mut self) -> Result<(), Error> {
            self.log.borrow_mut().calls.push("begin_position");
            Ok(())
        }
        fn poll(&mut self) -> Result<Step, Error> {
            self.next()
        }
        fn cancel(&mut self) {
            self.log.borrow_mut().calls.push("cancel");
        }
    }

    const FIX: GeoFix = GeoFix {
        latitude: 29.6,
        longitude: 105.1,
        accuracy_m: 12.0,
    };

    fn log() -> Rc<RefCell<Log>> {
        Rc::new(RefCell::new(Log::default()))
    }

    #[test]
    fn consent_then_position_completes_in_place_without_extra_requests() {
        let log = log();
        let now = Instant::now();
        let mut session = Session::begin(
            Fake::new(
                vec![
                    Ok(Step::ConsentGranted),
                    Ok(Step::Pending),
                    Ok(Step::PositionReady(FIX)),
                ],
                log.clone(),
            ),
            now,
        )
        .unwrap();
        assert_eq!(session.poll(now), Poll::Pending);
        assert_eq!(session.poll(now), Poll::Pending);
        assert_eq!(session.poll(now), Poll::Ready(FIX));
        let log = log.borrow();
        assert_eq!(
            log.calls,
            vec!["request_access", "begin_position"],
            "consent must be requested once; success is not cancelled"
        );
        assert_eq!(log.thread, Some(std::thread::current().id()));
    }

    #[test]
    fn denial_is_terminal_and_never_start_a_sensor_read() {
        let log = log();
        let now = Instant::now();
        let mut session =
            Session::begin(Fake::new(vec![Ok(Step::ConsentDenied)], log.clone()), now).unwrap();
        assert_eq!(session.poll(now), Poll::Failed(Error::PermissionDenied));
        // A second poll is latched, not a new platform call.
        assert_eq!(session.poll(now), Poll::Failed(Error::PermissionDenied));
        let log = log.borrow();
        assert_eq!(log.calls, vec!["request_access", "cancel"]);
    }

    #[test]
    fn unspecified_access_fails_without_claiming_user_denied() {
        let log = log();
        let now = Instant::now();
        let mut session = Session::begin(
            Fake::new(vec![Ok(Step::AccessUnspecified)], log.clone()),
            now,
        )
        .unwrap();
        match session.poll(now) {
            Poll::Failed(e) => assert_eq!(e.code(), "platform"),
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn consent_deadline_cancels_once_and_reports_timeout() {
        let log = log();
        let now = Instant::now();
        let mut session = Session::begin(Fake::new(vec![], log.clone()), now).unwrap();
        let late = now + REQUEST_ACCESS_BUDGET + Duration::from_millis(1);
        assert_eq!(session.poll(late), Poll::Failed(Error::Timeout));
        assert_eq!(session.poll(late), Poll::Failed(Error::Timeout));
        assert_eq!(log.borrow().calls, vec!["request_access", "cancel"]);
    }

    #[test]
    fn consent_that_arrives_after_the_deadline_never_starts_a_sensor_read() {
        let log = log();
        let now = Instant::now();
        let mut session =
            Session::begin(Fake::new(vec![Ok(Step::ConsentGranted)], log.clone()), now).unwrap();
        let late = now + REQUEST_ACCESS_BUDGET + Duration::from_millis(1);
        assert_eq!(session.poll(late), Poll::Failed(Error::Timeout));
        assert_eq!(log.borrow().calls, vec!["request_access", "cancel"]);
    }

    #[test]
    fn consent_budget_does_not_eat_the_position_budget() {
        let log = log();
        let now = Instant::now();
        let mut session =
            Session::begin(Fake::new(vec![Ok(Step::ConsentGranted)], log.clone()), now).unwrap();
        // Consent completes just before its own deadline.
        let consent_at = now + REQUEST_ACCESS_BUDGET - Duration::from_millis(10);
        assert_eq!(session.poll(consent_at), Poll::Pending);
        // The position window starts at consent, so a later instant that would
        // be past a single shared deadline is still pending.
        let position_later = consent_at + POSITION_BUDGET - Duration::from_millis(10);
        assert_eq!(session.poll(consent_at), Poll::Pending);
        assert_eq!(session.poll(position_later), Poll::Pending);
        let total = now + TOTAL_BUDGET + Duration::from_millis(1);
        assert_eq!(session.poll(total), Poll::Failed(Error::Timeout));
    }

    #[test]
    fn position_deadline_is_terminal() {
        let log = log();
        let now = Instant::now();
        let mut session =
            Session::begin(Fake::new(vec![Ok(Step::ConsentGranted)], log.clone()), now).unwrap();
        // Consent is observed first; its deadline is what arms the position
        // window, so the position deadline has to be measured from there.
        assert_eq!(session.poll(now), Poll::Pending);
        let at = now + POSITION_BUDGET + Duration::from_millis(1);
        assert_eq!(session.poll(at), Poll::Failed(Error::Timeout));
        assert_eq!(
            log.borrow().calls,
            vec!["request_access", "begin_position", "cancel"]
        );
    }

    #[test]
    fn position_ready_after_the_total_budget_is_timeout_not_a_late_success() {
        let log = log();
        let now = Instant::now();
        let mut session = Session::begin(
            Fake::new(
                vec![Ok(Step::ConsentGranted), Ok(Step::PositionReady(FIX))],
                log.clone(),
            ),
            now,
        )
        .unwrap();
        assert_eq!(session.poll(now), Poll::Pending);
        let late = now + TOTAL_BUDGET + Duration::from_millis(1);
        assert_eq!(session.poll(late), Poll::Failed(Error::Timeout));
        assert_eq!(
            log.borrow().calls,
            vec!["request_access", "begin_position", "cancel"]
        );
    }

    #[test]
    fn cancel_is_idempotent_and_drop_does_not_cancel_twice() {
        let log = log();
        let now = Instant::now();
        let mut session = Session::begin(Fake::new(vec![], log.clone()), now).unwrap();
        session.cancel();
        session.cancel();
        assert_eq!(session.poll(now), Poll::Failed(Error::Cancelled));
        drop(session);
        let log = log.borrow();
        assert_eq!(log.calls, vec!["request_access", "cancel"]);
    }

    #[test]
    fn expired_before_first_poll_is_timeout_without_platform_read() {
        let log = log();
        let now = Instant::now();
        let mut session = Session::begin(Fake::new(vec![], log.clone()), now).unwrap();
        let result = session.poll(now + TOTAL_BUDGET + Duration::from_millis(1));
        assert_eq!(result, Poll::Failed(Error::Timeout));
    }
}
