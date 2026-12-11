use crate::TransportAction;
use std::{
    panic::{catch_unwind, AssertUnwindSafe},
    sync::{
        mpsc::{self, Receiver, Sender},
        Arc, Condvar, Mutex, MutexGuard,
    },
};

/// Thread-safe, non-blocking notification used to wake the host UI after an
/// SMTC action reaches its queue. A typical callback posts a window message.
pub type WakeCallback = Arc<dyn Fn() + Send + Sync + 'static>;

struct GateState {
    active: bool,
    in_flight: usize,
    callback: Option<WakeCallback>,
}

struct GateInner {
    state: Mutex<GateState>,
    idle: Condvar,
}

#[derive(Clone)]
pub(crate) struct WakeGate(Arc<GateInner>);

impl WakeGate {
    pub(crate) fn new(callback: Option<WakeCallback>) -> Self {
        Self(Arc::new(GateInner {
            state: Mutex::new(GateState {
                active: true,
                in_flight: 0,
                callback,
            }),
            idle: Condvar::new(),
        }))
    }

    fn lock(&self) -> MutexGuard<'_, GateState> {
        self.0
            .state
            .lock()
            .unwrap_or_else(|error| error.into_inner())
    }

    fn enqueue(&self, sender: &Sender<TransportAction>, action: TransportAction) -> bool {
        let callback = {
            let mut state = self.lock();
            if !state.active || sender.send(action).is_err() {
                return false;
            }
            state.callback.clone().inspect(|_| state.in_flight += 1)
        };

        if let Some(callback) = callback {
            // Reserve the notification with the successful send, then release
            // the lock before entering (or dropping) any host-owned code.
            let _ = catch_unwind(AssertUnwindSafe(|| callback()));
            drop(callback);

            let mut state = self.lock();
            state.in_flight -= 1;
            if state.in_flight == 0 {
                self.0.idle.notify_all();
            }
        }
        true
    }

    /// Deactivates notifications and waits for callbacks already in progress.
    /// After this returns, no callback from this session can still be running.
    pub(crate) fn close(&self) {
        let retired_callback = {
            let mut state = self.lock();
            state.active = false;
            state.callback.take()
        };
        drop(retired_callback);

        let mut state = self.lock();
        while state.in_flight != 0 {
            state = self
                .0
                .idle
                .wait(state)
                .unwrap_or_else(|error| error.into_inner());
        }
    }

    #[cfg(test)]
    fn lock_is_available(&self) -> bool {
        self.0.state.try_lock().is_ok()
    }
}

#[derive(Clone)]
pub(crate) struct ActionSink {
    sender: Sender<TransportAction>,
    wake: WakeGate,
}

impl ActionSink {
    pub(crate) fn channel(
        callback: Option<WakeCallback>,
    ) -> (Self, Receiver<TransportAction>, WakeGate) {
        let (sender, receiver) = mpsc::channel();
        let wake = WakeGate::new(callback);
        (
            Self {
                sender,
                wake: wake.clone(),
            },
            receiver,
            wake,
        )
    }

    pub(crate) fn enqueue(&self, action: TransportAction) -> bool {
        self.wake.enqueue(&self.sender, action)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        sync::{
            atomic::{AtomicUsize, Ordering},
            mpsc, Arc, Barrier, Mutex,
        },
        thread,
        time::Duration,
    };

    #[test]
    fn callback_fires_only_after_action_is_queued_and_outside_gate_lock() {
        let receiver_slot = Arc::new(Mutex::new(None::<Receiver<TransportAction>>));
        let receiver_for_waker = receiver_slot.clone();
        let (woke_tx, woke_rx) = mpsc::channel();
        let gate_slot = Arc::new(Mutex::new(None::<WakeGate>));
        let gate_for_waker = gate_slot.clone();
        let callback: WakeCallback = Arc::new(move || {
            let gate = gate_for_waker.lock().unwrap().as_ref().unwrap().clone();
            let unlocked = gate.lock_is_available();
            let queued = receiver_for_waker
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .try_recv()
                .unwrap();
            woke_tx.send((unlocked, queued)).unwrap();
        });
        let (sink, receiver, gate) = ActionSink::channel(Some(callback));
        *receiver_slot.lock().unwrap() = Some(receiver);
        *gate_slot.lock().unwrap() = Some(gate.clone());

        let sink_copy = sink;
        thread::spawn(move || assert!(sink_copy.enqueue(TransportAction::Next)))
            .join()
            .unwrap();
        assert_eq!(
            woke_rx.recv_timeout(Duration::from_secs(1)).unwrap(),
            (true, TransportAction::Next)
        );
        gate.close();
    }

    #[test]
    fn failed_enqueue_does_not_wake() {
        let calls = Arc::new(AtomicUsize::new(0));
        let calls_for_waker = calls.clone();
        let callback: WakeCallback = Arc::new(move || {
            calls_for_waker.fetch_add(1, Ordering::SeqCst);
        });
        let (sink, receiver, _gate) = ActionSink::channel(Some(callback));
        drop(receiver);
        assert!(!sink.enqueue(TransportAction::Play));
        assert_eq!(calls.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn close_waits_for_in_flight_callback_then_permanently_suppresses_old_waker() {
        let (started_tx, started_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let release_rx = Mutex::new(release_rx);
        let calls = Arc::new(AtomicUsize::new(0));
        let calls_for_waker = calls.clone();
        let callback: WakeCallback = Arc::new(move || {
            calls_for_waker.fetch_add(1, Ordering::SeqCst);
            started_tx.send(()).unwrap();
            release_rx
                .lock()
                .unwrap()
                .recv_timeout(Duration::from_secs(3))
                .unwrap();
        });
        let (sink, receiver, gate) = ActionSink::channel(Some(callback));
        let late_sink = sink.clone();
        let enqueue = thread::spawn(move || assert!(sink.enqueue(TransportAction::Pause)));
        started_rx.recv_timeout(Duration::from_secs(1)).unwrap();

        let (closed_tx, closed_rx) = mpsc::channel();
        let (closing_tx, closing_rx) = mpsc::channel();
        let close_gate = gate.clone();
        let closer = thread::spawn(move || {
            closing_tx.send(()).unwrap();
            close_gate.close();
            closed_tx.send(()).unwrap();
        });
        closing_rx.recv_timeout(Duration::from_secs(1)).unwrap();
        assert!(closed_rx.recv_timeout(Duration::from_millis(40)).is_err());
        release_tx.send(()).unwrap();
        enqueue.join().unwrap();
        closed_rx.recv_timeout(Duration::from_secs(1)).unwrap();
        closer.join().unwrap();

        assert_eq!(receiver.try_recv(), Ok(TransportAction::Pause));
        // A callback retained by WinRT teardown cannot queue or wake again.
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert!(!late_sink.enqueue(TransportAction::Next));
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert_eq!(receiver.try_recv(), Err(mpsc::TryRecvError::Empty));
        gate.close();
    }

    #[test]
    fn parallel_producers_queue_every_action_before_waking() {
        const PRODUCERS: usize = 8;
        const PER_PRODUCER: usize = 128;
        let calls = Arc::new(AtomicUsize::new(0));
        let callback_calls = calls.clone();
        let callback: WakeCallback = Arc::new(move || {
            callback_calls.fetch_add(1, Ordering::SeqCst);
        });
        let (sink, receiver, gate) = ActionSink::channel(Some(callback));
        let start = Arc::new(Barrier::new(PRODUCERS));
        let producers: Vec<_> = (0..PRODUCERS)
            .map(|_| {
                let producer = sink.clone();
                let start = start.clone();
                thread::spawn(move || {
                    start.wait();
                    for _ in 0..PER_PRODUCER {
                        assert!(producer.enqueue(TransportAction::Play));
                    }
                })
            })
            .collect();
        for producer in producers {
            producer.join().unwrap();
        }
        gate.close();
        assert_eq!(receiver.try_iter().count(), PRODUCERS * PER_PRODUCER);
        assert_eq!(calls.load(Ordering::SeqCst), PRODUCERS * PER_PRODUCER);
        assert!(!sink.enqueue(TransportAction::Play));
    }

    #[test]
    fn closing_during_parallel_enqueues_has_no_late_wake_or_queue() {
        let calls = Arc::new(AtomicUsize::new(0));
        let callback_calls = calls.clone();
        let (entered_tx, entered_rx) = mpsc::channel();
        let callback: WakeCallback = Arc::new(move || {
            callback_calls.fetch_add(1, Ordering::SeqCst);
            let _ = entered_tx.send(());
        });
        let (sink, receiver, gate) = ActionSink::channel(Some(callback));
        let start = Arc::new(Barrier::new(5));
        let producers: Vec<_> = (0..4)
            .map(|_| {
                let sink = sink.clone();
                let start = start.clone();
                thread::spawn(move || {
                    start.wait();
                    (0..1_024)
                        .filter(|_| {
                            thread::yield_now();
                            sink.enqueue(TransportAction::Next)
                        })
                        .count()
                })
            })
            .collect();
        start.wait();
        entered_rx.recv_timeout(Duration::from_secs(3)).unwrap();
        gate.close();
        let calls_at_close = calls.load(Ordering::SeqCst);
        let accepted: usize = producers
            .into_iter()
            .map(|producer| producer.join().unwrap())
            .sum();
        assert_eq!(calls.load(Ordering::SeqCst), calls_at_close);
        assert_eq!(accepted, calls_at_close);
        assert_eq!(receiver.try_iter().count(), accepted);
        assert!(!sink.enqueue(TransportAction::Stop));
    }

    #[test]
    fn optional_waker_and_callback_unwind_do_not_break_cleanup() {
        let (sink, receiver, gate) = ActionSink::channel(None);
        assert!(sink.enqueue(TransportAction::Stop));
        assert_eq!(receiver.try_recv(), Ok(TransportAction::Stop));
        gate.close();
        assert!(!sink.enqueue(TransportAction::Play));

        let (sink, receiver, gate) = ActionSink::channel(Some(Arc::new(|| {
            panic!("injected host-waker panic");
        })));
        assert!(sink.enqueue(TransportAction::Pause));
        assert_eq!(receiver.try_recv(), Ok(TransportAction::Pause));
        gate.close();
        assert!(!sink.enqueue(TransportAction::Play));
    }

    #[test]
    fn close_releases_callback_even_while_old_handler_is_retained() {
        let captured = Arc::new(());
        let lifetime = Arc::downgrade(&captured);
        let (sink, _receiver, gate) = ActionSink::channel(Some(Arc::new(move || {
            let _keep_alive = &captured;
        })));
        assert!(lifetime.upgrade().is_some());
        gate.close();
        assert!(lifetime.upgrade().is_none());
        assert!(!sink.enqueue(TransportAction::Previous));
    }
}
