//! Lume's output-local vblank clock: one outstanding frame ticket, asleep at rest.
use std::{
    sync::{Arc, Condvar, Mutex},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use windows::Win32::Graphics::{
    Dwm::DwmFlush,
    Dxgi::{CreateDXGIFactory1, IDXGIFactory1, IDXGIOutput},
};
use windows_sys::Win32::{
    Graphics::Gdi::{
        EnumDisplaySettingsW, GetMonitorInfoW, MonitorFromWindow, DEVMODEW, ENUM_CURRENT_SETTINGS,
        MONITORINFOEXW, MONITOR_DEFAULTTONULL,
    },
    UI::WindowsAndMessaging::{GetSystemMetrics, PostMessageW, SM_CMONITORS},
};
pub const FRAME: u32 = 0x8511;

fn refresh_hz(monitor: isize) -> u32 {
    unsafe {
        let mut info: MONITORINFOEXW = std::mem::zeroed();
        info.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
        let mut mode: DEVMODEW = std::mem::zeroed();
        mode.dmSize = std::mem::size_of::<DEVMODEW>() as u16;
        if GetMonitorInfoW(monitor, &mut info.monitorInfo) == 0
            || EnumDisplaySettingsW(info.szDevice.as_ptr(), ENUM_CURRENT_SETTINGS, &mut mode) == 0
        {
            return 0;
        }
        mode.dmDisplayFrequency
    }
}

fn mixed_rates(rates: impl IntoIterator<Item = u32>) -> bool {
    let mut slowest = u32::MAX;
    let mut fastest = 0;
    for rate in rates {
        if rate > 1 {
            slowest = slowest.min(rate);
            fastest = fastest.max(rate);
            if fastest - slowest > 1 {
                return true;
            }
        }
    }
    false
}

fn prefer_output() -> bool {
    if unsafe { GetSystemMetrics(SM_CMONITORS) } < 2 {
        return false;
    }
    let targets = harbor_app_preferences::display::connected();
    mixed_rates(targets.iter().map(|target| refresh_hz(target.handle)))
}

fn wait_for_refresh(mut wait: impl FnMut() -> Option<Duration>) -> bool {
    for _ in 0..2 {
        let Some(elapsed) = wait() else {
            return false;
        };
        if elapsed >= Duration::from_millis(1) {
            return true;
        }
    }
    false
}

#[derive(Default)]
struct Gate {
    generation: usize,
    output_epoch: usize,
    active: bool,
    pending: bool,
    quit: bool,
    #[cfg(test)]
    display_ticks: u32,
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
        let forced = match std::env::var("HARBORDOCK_FRAME_SYNC").as_deref() {
            Ok("output") => Some(true),
            Ok("dwm") => Some(false),
            _ => None,
        };
        Self::spawn(hwnd, forced)
    }
    #[cfg(test)]
    pub(crate) fn with_output(hwnd: isize, local: bool) -> std::io::Result<Self> {
        Self::spawn(hwnd, Some(local))
    }
    fn spawn(hwnd: isize, forced: Option<bool>) -> std::io::Result<Self> {
        let gate = Arc::new((Mutex::new(Gate::default()), Condvar::new()));
        let pair = gate.clone();
        let worker = thread::Builder::new()
            .name("dock-vblank".into())
            .spawn(move || {
                let (lock, wake) = &*pair;
                let mut sync = OutputClock::default();
                let mut seen_epoch = None;
                let mut local = false;
                loop {
                    let state = wake
                        .wait_while(lock.lock().unwrap(), |s| !s.active && !s.quit)
                        .unwrap();
                    if state.quit {
                        break;
                    }
                    let generation = state.generation;
                    let epoch = state.output_epoch;
                    drop(state);
                    if seen_epoch != Some(epoch) {
                        seen_epoch = Some(epoch);
                        sync = OutputClock::default();
                        local = forced.unwrap_or_else(prefer_output);
                    }
                    sync.wait(hwnd, local);
                    let mut s = lock.lock().unwrap();
                    #[cfg(test)]
                    if sync.display.is_some() {
                        s.display_ticks += 1;
                    }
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
    #[cfg(test)]
    pub(crate) fn display_ticks(&self) -> u32 {
        self.gate.0.lock().unwrap().display_ticks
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
    display: Option<(isize, IDXGIFactory1, IDXGIOutput)>,
    retry: Option<Instant>,
}
impl OutputClock {
    fn resolve(monitor: isize) -> Option<(isize, IDXGIFactory1, IDXGIOutput)> {
        unsafe {
            let factory = CreateDXGIFactory1::<IDXGIFactory1>().ok()?;
            for index in 0.. {
                let adapter = factory.EnumAdapters1(index).ok()?;
                for slot in 0.. {
                    let Ok(output) = adapter.EnumOutputs(slot) else {
                        break;
                    };
                    if output.GetDesc().is_ok_and(|desc| {
                        desc.AttachedToDesktop.as_bool() && desc.Monitor.0 as isize == monitor
                    }) {
                        return Some((monitor, factory, output));
                    }
                }
            }
        }
        None
    }
    fn wait_on_display(&mut self, hwnd: isize) -> bool {
        if self.retry.is_some_and(|deadline| Instant::now() < deadline) {
            return false;
        }
        let monitor = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONULL) };
        if monitor == 0 {
            self.display = None;
            return false;
        }
        if !self.display.as_ref().is_some_and(|(current, factory, _)| {
            *current == monitor && unsafe { factory.IsCurrent().as_bool() }
        }) {
            self.display = Self::resolve(monitor);
        }
        if let Some((_, _, output)) = &self.display {
            if wait_for_refresh(|| {
                let start = Instant::now();
                unsafe { output.WaitForVBlank() }.ok()?;
                Some(start.elapsed())
            }) {
                return true;
            }
        }
        self.display = None;
        self.retry = Some(Instant::now() + Duration::from_secs(1));
        false
    }
    fn wait(&mut self, hwnd: isize, local: bool) {
        if local && self.wait_on_display(hwnd) {
            return;
        }
        let start = Instant::now();
        let _ = unsafe { DwmFlush() };
        if start.elapsed() < Duration::from_millis(1) {
            thread::sleep(Duration::from_millis(8));
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_distinct_known_refresh_rates_need_an_output_clock() {
        assert!(!mixed_rates([]));
        assert!(!mixed_rates([144]));
        assert!(!mixed_rates([60, 59, 0, 1]));
        assert!(!mixed_rates([120, 120, 120]));
        assert!(mixed_rates([60, 120]));
        assert!(mixed_rates([144, 0, 60]));
        assert!(mixed_rates([144, 165, 240]));
    }

    #[test]
    fn one_short_vblank_wait_does_not_trigger_a_second_of_fallback() {
        let short = Some(Duration::from_micros(400));
        let normal = Some(Duration::from_millis(7));
        for (samples, expected) in [
            (vec![normal], true),
            (vec![short, normal], true),
            (vec![short, short], false),
            (vec![short, None], false),
            (vec![None], false),
        ] {
            let mut attempts = samples.into_iter();
            assert_eq!(wait_for_refresh(|| attempts.next().unwrap()), expected);
            assert!(attempts.next().is_none());
        }
    }

    #[test]
    #[ignore = "requires a physical display reporting a refresh rate"]
    fn current_display_modes_can_be_read_by_monitor_handle() {
        let targets = harbor_app_preferences::display::connected();
        let rates: Vec<_> = targets
            .iter()
            .map(|target| refresh_hz(target.handle))
            .collect();
        println!("refresh_hz={rates:?} output={}", prefer_output());
        assert!(rates.first().is_some_and(|rate| *rate > 1));
        assert_eq!(prefer_output(), mixed_rates(rates));
    }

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
