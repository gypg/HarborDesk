//! Independent, bounded Wi-Fi and classic Bluetooth request lanes.
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crate::bluetooth::read_paired_bluetooth;
use crate::model::{outcome_for_scan, LoadResult, Outcome, Page, Problem};
use crate::wifi::WlanClient;

/// Wake-up only. Drain `try_results`; no device data travels in the message.
pub const WM_APP_RADIO: u32 = windows_sys::Win32::UI::WindowsAndMessaging::WM_APP + 0x41;

type Mailbox = Arc<(Mutex<Pending>, Condvar)>;
type Results = Arc<Mutex<[Option<LoadResult>; 2]>>;
type Read = Box<dyn FnMut() -> Outcome + Send>;

pub struct RadioWorker {
    mailboxes: [Mailbox; 2],
    results: Results,
    joins: [Option<JoinHandle<()>>; 2],
}

#[derive(Default)]
struct Pending {
    generation: Option<u64>,
    stop: bool,
}

fn index(page: Page) -> usize {
    usize::from(page == Page::Bluetooth)
}

impl RadioWorker {
    /// Starts two idle lanes. Neither opens a device until an explicit request.
    /// Existing callers may retain their page-scoped workers; one instance can
    /// now also safely serve both pages.
    pub fn start(hwnd: usize) -> Result<Self, String> {
        let mut wlan = None;
        Self::with_readers(
            hwnd,
            Box::new(move || {
                let backend = wlan.get_or_insert_with(Backend::new);
                backend.refresh_wifi()
            }),
            Box::new(|| match read_paired_bluetooth() {
                Ok(devices) => Outcome::Bluetooth(devices),
                Err(problem) => Outcome::Problem(problem),
            }),
        )
    }

    fn with_readers(hwnd: usize, wifi: Read, bluetooth: Read) -> Result<Self, String> {
        let results = Arc::new(Mutex::new([None, None]));
        let mut worker = Self {
            mailboxes: std::array::from_fn(|_| {
                Arc::new((Mutex::new(Pending::default()), Condvar::new()))
            }),
            results,
            joins: [None, None],
        };
        for (page, read) in [(Page::Wifi, wifi), (Page::Bluetooth, bluetooth)] {
            let mailbox = worker.mailboxes[index(page)].clone();
            let results = worker.results.clone();
            let name = match page {
                Page::Wifi => "radio-panel-wifi",
                Page::Bluetooth => "radio-panel-bluetooth",
            };
            let join = std::thread::Builder::new()
                .name(name.into())
                .spawn(move || worker_loop(mailbox, results, hwnd, page, read))
                .map_err(|e| format!("无法启动无线读取线程：{e}"))?;
            worker.joins[index(page)] = Some(join);
        }
        Ok(worker)
    }

    /// One pending generation per page; a burst replaces the queued request.
    pub fn request(&self, page: Page, generation: u64) -> Result<(), String> {
        let (lock, ready) = &*self.mailboxes[index(page)];
        let mut pending = lock.lock().unwrap_or_else(|p| p.into_inner());
        if pending.stop {
            return Err("无线读取线程已停止".into());
        }
        pending.generation = Some(generation);
        ready.notify_one();
        Ok(())
    }

    /// At most one reply per page. A busy page cannot evict the other reply.
    pub fn try_results(&self) -> Vec<LoadResult> {
        self.results
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .iter_mut()
            .filter_map(Option::take)
            .collect()
    }

    /// One 250 ms deadline for both lanes; no new work or notifications after stop.
    pub fn shutdown(&mut self) {
        for mailbox in &self.mailboxes {
            let (lock, ready) = &**mailbox;
            let mut pending = lock.lock().unwrap_or_else(|p| p.into_inner());
            pending.stop = true;
            pending.generation = None;
            ready.notify_all();
        }
        self.results
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .fill(None);
        let deadline = Instant::now() + Duration::from_millis(250);
        for join in &mut self.joins {
            if let Some(join) = join.take() {
                while !join.is_finished() && Instant::now() < deadline {
                    std::thread::sleep(Duration::from_millis(5));
                }
                if join.is_finished() {
                    let _ = join.join();
                }
                // A still-blocked OS call is detached, never joined indefinitely.
            }
        }
    }
}

impl Drop for RadioWorker {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn worker_loop(mailbox: Mailbox, results: Results, hwnd: usize, page: Page, mut read: Read) {
    loop {
        let generation = {
            let (lock, ready) = &*mailbox;
            let mut pending = lock.lock().unwrap_or_else(|p| p.into_inner());
            while pending.generation.is_none() && !pending.stop {
                pending = ready.wait(pending).unwrap_or_else(|p| p.into_inner());
            }
            if pending.stop {
                return;
            }
            pending.generation.take().expect("pending request checked")
        };
        // No mailbox or result lock is held while executing a provider.
        let read_result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(&mut read));
        let stopped = read_result.is_err();
        let outcome = read_result.unwrap_or(Outcome::Problem(Problem::WorkerStopped));
        let (lock, _) = &*mailbox;
        let mut pending = lock.lock().unwrap_or_else(|p| p.into_inner());
        if pending.stop {
            return;
        }
        if stopped {
            pending.stop = true;
            pending.generation = None;
        }
        results.lock().unwrap_or_else(|p| p.into_inner())[index(page)] = Some(LoadResult {
            page,
            generation,
            outcome,
        });
        if hwnd != 0 {
            unsafe {
                windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW(
                    hwnd as _,
                    WM_APP_RADIO,
                    0,
                    0,
                );
            }
        }
        if stopped {
            return;
        }
    }
}

/// The WLAN handle lives on its page's worker only.
struct Backend {
    wlan: Option<WlanClient>,
}

impl Backend {
    fn new() -> Self {
        Self { wlan: None }
    }

    fn refresh_wifi(&mut self) -> Outcome {
        if self.wlan.is_none() {
            match WlanClient::open() {
                Ok(client) => self.wlan = Some(client),
                Err(problem) => return Outcome::Problem(problem),
            }
        }
        let outcome = match self.wlan.as_mut().expect("opened WLAN").scan_and_read() {
            Ok(wait) => outcome_for_scan(wait),
            Err(problem) => Outcome::Problem(problem),
        };
        if matches!(outcome, Outcome::Problem(_)) {
            // Retry adapter/service discovery at the next explicit refresh.
            self.wlan = None;
        }
        outcome
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    fn receive(worker: &RadioWorker) -> LoadResult {
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            if let Some(result) = worker.try_results().pop() {
                return result;
            }
            assert!(Instant::now() < deadline, "fixture worker did not reply");
            std::thread::yield_now();
        }
    }

    #[test]
    fn blocked_wifi_does_not_block_bluetooth_and_pending_wifi_is_coalesced() {
        let (entered, entry) = mpsc::channel();
        let (release, gate) = mpsc::channel();
        let (called, calls) = mpsc::channel();
        let mut count = 0;
        let mut worker = RadioWorker::with_readers(
            0,
            Box::new(move || {
                count += 1;
                called.send(count).unwrap();
                if count == 1 {
                    entered.send(()).unwrap();
                    gate.recv().unwrap();
                }
                Outcome::Wifi(vec![])
            }),
            Box::new(|| Outcome::Bluetooth(vec![])),
        )
        .unwrap();
        assert!(calls.try_recv().is_err());
        worker.request(Page::Wifi, 1).unwrap();
        entry.recv_timeout(Duration::from_secs(2)).unwrap();
        for generation in 2..=100 {
            worker.request(Page::Wifi, generation).unwrap();
        }
        worker.request(Page::Bluetooth, 101).unwrap();
        let result = receive(&worker);
        assert_eq!((result.page, result.generation), (Page::Bluetooth, 101));
        assert_eq!(calls.try_iter().collect::<Vec<_>>(), [1]);
        release.send(()).unwrap();
        assert_eq!(calls.recv_timeout(Duration::from_secs(2)).unwrap(), 2);
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            if worker.try_results().iter().any(|r| r.generation == 100) {
                break;
            }
            assert!(Instant::now() < deadline);
            std::thread::yield_now();
        }
        assert!(calls.try_recv().is_err());
        worker.shutdown();
        assert!(worker.request(Page::Wifi, 102).is_err());
    }

    #[test]
    fn blocked_bluetooth_does_not_block_wifi_or_shutdown() {
        let (entered, entry) = mpsc::channel();
        let (release, gate) = mpsc::channel();
        let mut worker = RadioWorker::with_readers(
            0,
            Box::new(|| Outcome::Wifi(vec![])),
            Box::new(move || {
                entered.send(()).unwrap();
                gate.recv().unwrap();
                Outcome::Bluetooth(vec![])
            }),
        )
        .unwrap();
        worker.request(Page::Bluetooth, 1).unwrap();
        entry.recv_timeout(Duration::from_secs(2)).unwrap();
        worker.request(Page::Wifi, 2).unwrap();
        assert_eq!(receive(&worker).page, Page::Wifi);
        let start = Instant::now();
        worker.shutdown();
        assert!(start.elapsed() < Duration::from_secs(1));
        release.send(()).unwrap();
        assert!(worker.try_results().is_empty());
    }
}
