//! Opt-in samples of DXGI's last *reported* presentation, not a timestamp for the current Present.
use std::{
    cell::RefCell,
    fs::OpenOptions,
    io::{self, BufWriter, Write},
    path::PathBuf,
    time::Instant,
};
use windows::{
    core::HRESULT,
    Win32::Graphics::Dxgi::{IDXGISwapChain1, DXGI_FRAME_STATISTICS},
};
use windows_sys::Win32::Graphics::Gdi::{MonitorFromWindow, MONITOR_DEFAULTTONEAREST};

const LIMIT: usize = 32_768;
struct Row {
    phase: usize,
    epoch: u64,
    query_us: u128,
    present_hr: HRESULT,
    last_submit: Option<u32>,
    stats: Option<Result<DXGI_FRAME_STATISTICS, HRESULT>>,
}
struct Trace {
    path: PathBuf,
    origin: Instant,
    phase: usize,
    epoch: u64,
    output: Option<isize>,
    rows: Vec<Row>,
    omitted: u64,
}
thread_local! {
    static TRACE: RefCell<Option<Trace>> = RefCell::new(std::env::var_os("HARBORDOCK_PRESENT_TRACE")
        .filter(|p| !p.is_empty()).map(|path| Trace {
            path: path.into(), origin: Instant::now(), phase: 0, epoch: 0, output: None,
            rows: Vec::new(), omitted: 0,
        }));
}
fn enabled(f: impl FnOnce(&mut Trace)) {
    TRACE.with(|t| {
        if let Some(t) = t.borrow_mut().as_mut() {
            f(t);
        }
    });
}
pub(super) fn phase(n: usize) {
    enabled(|t| t.phase = n);
}
pub(crate) fn new_epoch() {
    enabled(|t| {
        t.epoch += 1;
        t.output = None;
    });
}

pub(crate) fn sample(swap: &IDXGISwapChain1, present_hr: HRESULT) {
    enabled(|t| unsafe {
        if t.rows.len() == LIMIT {
            t.omitted += 1;
            return;
        }
        let output = swap
            .GetHwnd()
            .ok()
            .map(|h| MonitorFromWindow(h.0 as isize, MONITOR_DEFAULTTONEAREST));
        if output != t.output {
            t.epoch += 1;
            t.output = output;
        }
        let query_us = t.origin.elapsed().as_micros();
        let (last_submit, stats) = if present_hr.0 == 0 {
            let mut s = DXGI_FRAME_STATISTICS::default();
            (
                swap.GetLastPresentCount().ok(),
                Some(
                    swap.GetFrameStatistics(&mut s)
                        .map(|_| s)
                        .map_err(|e| e.code()),
                ),
            )
        } else {
            (None, None)
        };
        t.rows.push(Row {
            epoch: t.epoch,
            phase: t.phase,
            query_us,
            present_hr,
            last_submit,
            stats,
        });
    });
}

impl Trace {
    fn write(self) -> io::Result<()> {
        let mut out = BufWriter::new(
            OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(self.path)?,
        );
        writeln!(out, "epoch,phase,query_us,present_hr,last_submit,stats_hr,present,refresh,sync_refresh,sync_qpc,omitted")?;
        for r in self.rows {
            write!(
                out,
                "{},{},{},{:08x},",
                r.epoch, r.phase, r.query_us, r.present_hr.0 as u32
            )?;
            if let Some(id) = r.last_submit {
                write!(out, "{id}")?;
            }
            match r.stats {
                Some(Ok(s)) => writeln!(
                    out,
                    ",00000000,{},{},{},{},0",
                    s.PresentCount, s.PresentRefreshCount, s.SyncRefreshCount, s.SyncQPCTime
                )?,
                Some(Err(e)) => writeln!(out, ",{:08x},,,,,0", e.0 as u32)?,
                None => writeln!(out, ",,,,,,0")?,
            }
        }
        if self.omitted != 0 {
            writeln!(out, ",,,,,,,,,,{}", self.omitted)?;
        }
        out.flush()
    }
}
pub(super) fn save() {
    TRACE.with(|slot| {
        if let Some(t) = slot.borrow_mut().take() {
            if let Err(e) = t.write() {
                eprintln!("DXGI 诊断记录写入失败：{e}");
            }
        }
    });
}
