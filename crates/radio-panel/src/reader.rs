//! Background reads for the radio panel.
//!
//! One long-lived worker owns the WLAN handle (WlanOpenHandle is expensive and
//! not designed to be called per refresh).  The UI posts requests, the worker
//! completes them in order and wakes the window with WM_APP_RADIO.  A stuck
//! system call therefore occupies exactly one thread, never one thread per
//! refresh, and never blocks window close: the window stops listening and
//! returns while the worker is left to finish or be reclaimed at process exit.
//!
use std::collections::VecDeque;
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;

use crate::bluetooth::read_paired_bluetooth;
use crate::model::{outcome_for_scan, LoadResult, Outcome, Page, Problem};
use crate::wifi::WlanClient;

/// Posted by the worker after publishing a result.  `wparam` is unused;
/// the window drains [`RadioWorker::try_results`] on receipt.
pub const WM_APP_RADIO: u32 = windows_sys::Win32::UI::WindowsAndMessaging::WM_APP + 0x41;

pub struct RadioWorker {
    mailbox: Arc<(Mutex<Mailbox>, Condvar)>,
    results: Arc<Mutex<VecDeque<LoadResult>>>,
    join: Option<JoinHandle<()>>,
}

/// One pending request slot per page.  A newer request overwrites the older
/// one instead of growing a queue, so a stuck system call cannot accumulate
/// work from repeated clicks.
#[derive(Default)]
struct Mailbox {
    wifi: Option<u64>,
    bluetooth: Option<u64>,
    stop: bool,
}

impl RadioWorker {
    /// Starts one worker thread.  `hwnd` is only used for PostMessageW and is
    /// stored as an integer so the worker is Send even on non-Windows builds
    /// of the pure tests.
    pub fn start(hwnd: usize) -> Result<Self, String> {
        let mailbox = Arc::new((Mutex::new(Mailbox::default()), Condvar::new()));
        let results = Arc::new(Mutex::new(VecDeque::new()));
        let worker_mailbox = mailbox.clone();
        let shared = results.clone();
        let join = std::thread::Builder::new()
            .name("radio-panel-reader".into())
            .spawn(move || worker_loop(worker_mailbox, shared, hwnd))
            .map_err(|e| format!("无法启动无线面板后台线程：{e}"))?;
        Ok(Self {
            mailbox,
            results,
            join: Some(join),
        })
    }

    pub fn request(&self, page: Page, generation: u64) -> Result<(), String> {
        let (lock, ready) = &*self.mailbox;
        let mut mailbox = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if mailbox.stop {
            return Err("无线面板后台线程已停止".to_string());
        }
        match page {
            Page::Wifi => mailbox.wifi = Some(generation),
            Page::Bluetooth => mailbox.bluetooth = Some(generation),
        }
        ready.notify_one();
        Ok(())
    }

    /// Pull all results published so far.  Called from the UI thread in the
    /// WM_APP_RADIO handler; the lock is never held across a system call.
    pub fn try_results(&self) -> Vec<LoadResult> {
        let mut queue = match self.results.lock() {
            Ok(queue) => queue,
            Err(poisoned) => poisoned.into_inner(),
        };
        queue.drain(..).collect()
    }

    /// Ask the worker to stop and join briefly.  Joining is bounded: a stuck
    /// WLAN call must not keep the window from closing, so after 250 ms the
    /// thread is detached and process exit reclaims it.
    pub fn shutdown(&mut self) {
        {
            let (lock, ready) = &*self.mailbox;
            let mut mailbox = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            mailbox.stop = true;
            ready.notify_all();
        }
        if let Some(join) = self.join.take() {
            let deadline = std::time::Instant::now() + std::time::Duration::from_millis(250);
            while !join.is_finished() && std::time::Instant::now() < deadline {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            // Dropping the JoinHandle detaches a still-running system call.
            drop(join);
        }
    }
}

impl Drop for RadioWorker {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn worker_loop(
    mailbox: Arc<(Mutex<Mailbox>, Condvar)>,
    results: Arc<Mutex<VecDeque<LoadResult>>>,
    hwnd: usize,
) {
    let mut backend = Backend::new();
    loop {
        let (wifi, bluetooth) = {
            let (lock, ready) = &*mailbox;
            let mut pending = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            while pending.wifi.is_none() && pending.bluetooth.is_none() && !pending.stop {
                pending = ready
                    .wait(pending)
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
            }
            if pending.stop {
                return;
            }
            (pending.wifi.take(), pending.bluetooth.take())
        };
        if let Some(generation) = wifi {
            let outcome = backend.refresh_wifi();
            publish(&results, Page::Wifi, generation, outcome, hwnd);
        }
        if let Some(generation) = bluetooth {
            let outcome = backend.read_bluetooth();
            publish(&results, Page::Bluetooth, generation, outcome, hwnd);
        }
    }
}

fn publish(
    results: &Mutex<VecDeque<LoadResult>>,
    page: Page,
    generation: u64,
    outcome: Outcome,
    hwnd: usize,
) {
    {
        let mut queue = match results.lock() {
            Ok(queue) => queue,
            Err(poisoned) => poisoned.into_inner(),
        };
        // More than 4 unconsumed results means the window is gone or not
        // pumping messages; discard old ones instead of growing forever.
        if queue.len() >= 4 {
            queue.pop_front();
        }
        queue.push_back(LoadResult {
            page,
            generation,
            outcome,
        });
    }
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
}

/// Native Wi-Fi and classic Bluetooth.  Holds the WLAN client handle for the
/// life of the worker; the Bluetooth radio handle is opened per request and
/// closed immediately.
struct Backend {
    wlan: Option<WlanClient>,
    wlan_init_error: Option<Problem>,
}

impl Backend {
    fn new() -> Self {
        Self {
            wlan: None,
            wlan_init_error: None,
        }
    }

    /// Every Wi-Fi request is user-initiated (window open, tab open, refresh).
    /// Trigger a real scan, wait for its completion notification within
    /// [`SCAN_WAIT`], and only then read the available-network list.  A failed
    /// scan is an explicit problem, never an empty list.
    fn refresh_wifi(&mut self) -> Outcome {
        if self.wlan.is_none() && self.wlan_init_error.is_none() {
            match WlanClient::open() {
                Ok(client) => self.wlan = Some(client),
                Err(problem) => self.wlan_init_error = Some(problem),
            }
        }
        if let Some(problem) = self.wlan_init_error {
            // Transient service failures may recover: forget the cached
            // failure so the next explicit refresh retries.
            self.wlan_init_error = None;
            return Outcome::Problem(problem);
        }
        let Some(client) = self.wlan.as_mut() else {
            return Outcome::Problem(Problem::NoAdapter);
        };
        match client.scan_and_read() {
            Ok(wait) => {
                let outcome = outcome_for_scan(wait);
                if matches!(outcome, Outcome::Problem(Problem::NoAdapter)) {
                    self.wlan = None;
                }
                outcome
            }
            Err(problem) => {
                if matches!(problem, Problem::NoAdapter) {
                    // Adapter removed; reopen on the next request.
                    self.wlan = None;
                }
                Outcome::Problem(problem)
            }
        }
    }

    fn read_bluetooth(&mut self) -> Outcome {
        match read_paired_bluetooth() {
            Ok(devices) => Outcome::Bluetooth(devices),
            Err(problem) => Outcome::Problem(problem),
        }
    }
}
