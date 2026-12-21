//! Lume's output-local vblank clock: one outstanding frame ticket, asleep at rest.
use std::{
    sync::{Arc, Condvar, Mutex},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use windows::Win32::Graphics::Dwm::DwmFlush;
use windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW;
pub const FRAME: u32 = 0x8511;
#[derive(Default)]
struct Gate {
    generation: usize,
    output_epoch: usize,
    active: bool,
    pending: bool,
    quit: bool,
}
impl Gate {
    fn start(&mut self) {
        if !self.active {
            self.generation = self.generation.wrapping_add(1);
            self.active = true;
            self.pending = false;
        }
    }
    fn ticket(&mut self, g: usize) -> bool {
        if self.active && !self.pending && g == self.generation && !self.quit {
            self.pending = true;
            true
        } else {
            false
        }
    }
    fn consume(&mut self, g: usize) -> bool {
        if self.active && self.pending && g == self.generation {
            self.pending = false;
            true
        } else {
            false
        }
    }
}
pub struct FrameClock {
    gate: Arc<(Mutex<Gate>, Condvar)>,
    worker: Option<JoinHandle<()>>,
}
impl FrameClock {
    pub fn new(hwnd: isize) -> std::io::Result<Self> {
        let gate = Arc::new((Mutex::new(Gate::default()), Condvar::new()));
        let pair = gate.clone();
        let worker = thread::Builder::new()
            .name("dock-vblank".into())
            .spawn(move || {
                let (lock, wake) = &*pair;
                let mut sync = OutputClock::default();
                let mut seen_epoch = 0;
                loop {
                    let state = wake
                        .wait_while(lock.lock().unwrap(), |s| !s.active && !s.quit)
                        .unwrap();
                    if state.quit {
                        break;
                    }
                    let generation = state.generation;
                    if seen_epoch != state.output_epoch {
                        seen_epoch = state.output_epoch;
                        sync = OutputClock::default();
                    }
                    drop(state);
                    sync.wait(hwnd);
                    let mut s = lock.lock().unwrap();
                    if s.ticket(generation)
                        && unsafe { PostMessageW(hwnd, FRAME, generation, 0) } == 0
                    {
                        s.pending = false;
                    }
                }
            })?;
        Ok(Self {
            gate,
            worker: Some(worker),
        })
    }
    pub fn start(&self) {
        self.gate.0.lock().unwrap().start();
        self.gate.1.notify_one();
    }
    pub fn reset_output(&self) {
        let mut s = self.gate.0.lock().unwrap();
        s.output_epoch = s.output_epoch.wrapping_add(1);
        s.generation = s.generation.wrapping_add(1);
        s.pending = false;
    }
    pub fn pause(&self) {
        let mut s = self.gate.0.lock().unwrap();
        s.active = false;
        s.pending = false;
    }
    pub fn consume(&self, g: usize) -> bool {
        self.gate.0.lock().unwrap().consume(g)
    }
}
impl Drop for FrameClock {
    fn drop(&mut self) {
        self.gate.0.lock().unwrap().quit = true;
        self.gate.1.notify_one();
        if let Some(w) = self.worker.take() {
            let _ = w.join();
        }
    }
}
#[derive(Default)]
struct OutputClock {
    fast_returns: u8,
}
impl OutputClock {
    fn wait(&mut self, _h: isize) {
        unsafe {
            let start = Instant::now();
            let _ = DwmFlush();
            if start.elapsed() < Duration::from_millis(1) {
                self.fast_returns = self.fast_returns.saturating_add(1);
                thread::sleep(Duration::from_millis(8));
            } else {
                self.fast_returns = 0;
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stale_and_backlogged_frames_are_not_run() {
        let mut g = Gate::default();
        g.start();
        let a = g.generation;
        assert!(g.ticket(a));
        assert!(!g.ticket(a));
        g.start();
        assert!(g.consume(a));
        assert!(!g.consume(a));
        g.active = false;
        g.start();
        let b = g.generation;
        assert_ne!(a, b);
        assert!(!g.ticket(a));
        assert!(g.ticket(b));
        assert!(!g.consume(a));
        assert!(g.consume(b));
    }
}
