"""Exact, fail-closed edits for the exported .26 snapshot, never the worktree."""
from __future__ import annotations

import difflib
import hashlib
import json
from pathlib import Path

COMMIT = "876345d1ad51e91e0d53dcca6eb12c2ecc3acede"
DOCK = "crates/dock-preview/"
EDITS: dict[str, list[tuple[str, str]]] = {}


def edit(path: str, before: str, after: str) -> None:
    EDITS.setdefault(DOCK + path, []).append((before, after))


edit("src/main.rs", "mod frame_clock;", "mod frame_clock;\nmod frame_probe;")
edit("src/main.rs", 'println!("HarborDesk Dock {VERSION}");',
     'println!("HarborDesk Dock {VERSION} FRAME-STAGE-PROBE diagnostic source=876345d1 NOT-FOR-DISTRIBUTION");')
edit("src/main.rs", "fn main() {\n    let args:", """fn main() {
    if let Err(e) = frame_probe::init() {
        eprintln!("{e}");
        std::process::exit(2);
    }
    let args:""")
edit("src/main.rs", "    if let Err(e) = run(&args) {", """    let result = run(&args);
    if let Err(e) = frame_probe::finish(result.is_ok()) {
        eprintln!("{e}");
        std::process::exit(2);
    }
    if let Err(e) = result {""")

edit("dock.rc", '"HarborDesk Interactive Dock\\0"', '"DIAGNOSTIC ONLY - HarborDock Frame Stage Probe\\0"')
edit("dock.rc", '"HarborDesk\\0"', '"HarborDock Frame Stage Probe (NOT FOR DISTRIBUTION)\\0"')
edit("dock.rc", '"@VERSION@\\0"', '"@VERSION@ DIAGNOSTIC\\0"')
# FileVersion and ProductVersion deliberately have the same replacement.
edit("dock.rc", '"HarborDock.exe\\0"', '"HarborDock-frame-stage-probe-26.exe\\0"')

edit("src/frame_clock.rs", "pub const FRAME: u32 = 0x8511;",
     "use crate::frame_probe as probe;\npub const FRAME: u32 = 0x8511;")
edit("src/frame_clock.rs", "    pending: bool,", "    pending: bool,\n    probe_pending: Option<probe::Token>,")
edit("src/frame_clock.rs", """                    let state = wake
                        .wait_while(lock.lock().unwrap(), |s| !s.active && !s.quit)
                        .unwrap();
                    if state.quit {
                        break;
                    }""", """                    let state = lock.lock().unwrap();
                    let idle = !state.active && !state.quit;
                    if idle {
                        probe::clock(probe::Token { generation: state.generation, ticket: 0 }, "idle_wait_begin", 0);
                    }
                    let state = wake.wait_while(state, |s| !s.active && !s.quit).unwrap();
                    if idle {
                        probe::clock(probe::Token { generation: state.generation, ticket: 0 }, "idle_wait_end", 0);
                    }
                    if state.quit {
                        probe::clock(probe::Token { generation: state.generation, ticket: 0 }, "worker_exit", 0);
                        break;
                    }""")
edit("src/frame_clock.rs", """                    sync.wait(hwnd);
                    let mut s = lock.lock().unwrap();
                    if s.ticket(generation)
                        && unsafe { PostMessageW(hwnd, FRAME, generation, 0) } == 0
                    {
                        s.pending = false;
                    }""", """                    let ticket = probe::token(generation);
                    probe::clock(ticket, "wait_begin", 0);
                    let source = sync.wait(hwnd, ticket);
                    probe::clock(ticket, "wait_end", source);
                    probe::clock(ticket, "gate_lock_begin", 0);
                    let mut s = lock.lock().unwrap();
                    probe::clock(ticket, "gate_lock_end", 0);
                    if s.ticket(generation) {
                        s.probe_pending = Some(ticket);
                        probe::clock(ticket, "ticket_accept", 0);
                        probe::clock(ticket, "post_begin", 0);
                        let posted = unsafe { PostMessageW(hwnd, FRAME, generation, ticket.ticket as isize) };
                        probe::clock(ticket, "post_end", posted as i64);
                        if posted == 0 {
                            s.pending = false;
                            s.probe_pending = None;
                            probe::clock(ticket, "pending_cancel", 4);
                        }
                    } else {
                        let reasons = (s.quit as i64) | ((!s.active as i64) << 1)
                            | (((generation != s.generation) as i64) << 2) | ((s.pending as i64) << 3);
                        probe::clock(ticket, "ticket_reject", reasons);
                    }""")
edit("src/frame_clock.rs", """        Ok(Self {
            gate,""", """        probe::mark("clock_create", 0);
        Ok(Self {
            gate,""")
edit("src/frame_clock.rs", """        self.gate.0.lock().unwrap().start();
        self.gate.1.notify_one();""", """        {
            let mut s = self.gate.0.lock().unwrap();
            let was_active = s.active;
            s.start();
            probe::ui(probe::Token { generation: s.generation, ticket: 0 },
                if was_active { "clock_start_noop" } else { "clock_active" }, 0);
        }
        self.gate.1.notify_one();""")
edit("src/frame_clock.rs", """        s.output_epoch = s.output_epoch.wrapping_add(1);""", """        if let Some(ticket) = s.probe_pending.take() { probe::ui(ticket, "pending_cancel", 2); }
        s.output_epoch = s.output_epoch.wrapping_add(1);""")
edit("src/frame_clock.rs", """        s.generation = s.generation.wrapping_add(1);
        s.pending = false;
    }
    pub fn pause""", """        s.generation = s.generation.wrapping_add(1);
        s.pending = false;
        probe::ui(probe::Token { generation: s.generation, ticket: 0 }, "clock_reset", 0);
    }
    pub fn pause""")
edit("src/frame_clock.rs", """        s.active = false;
        s.pending = false;
    }
    pub fn consume""", """        if let Some(ticket) = s.probe_pending.take() { probe::ui(ticket, "pending_cancel", 1); }
        s.active = false;
        s.pending = false;
        probe::ui(probe::Token { generation: s.generation, ticket: 0 }, "clock_idle", 0);
    }
    pub fn consume""")
edit("src/frame_clock.rs", """        self.gate.0.lock().unwrap().consume(g)""", """        let span = probe::span("consume_begin", "consume_end");
        let mut s = self.gate.0.lock().unwrap();
        let consumed = s.consume(g);
        if consumed {
            if s.probe_pending.take() != Some(probe::current()) { probe::mark("ticket_mismatch", 0); }
        }
        drop(s);
        span.end(consumed as i64);
        consumed""")
edit("src/frame_clock.rs", """        self.gate.0.lock().unwrap().quit = true;
        self.gate.1.notify_one();
        if let Some(w) = self.worker.take() {
            let _ = w.join();
        }""", """        probe::mark("clock_stop", 0);
        {
            let mut s = self.gate.0.lock().unwrap();
            if let Some(ticket) = s.probe_pending.take() { probe::ui(ticket, "pending_cancel", 3); }
            s.quit = true;
        }
        self.gate.1.notify_one();
        if let Some(w) = self.worker.take() {
            probe::mark("clock_join_begin", 0);
            let result = w.join();
            probe::mark("clock_join_end", if result.is_ok() { 0 } else { -1 });
        }""")
edit("src/frame_clock.rs", "    fn wait(&mut self, h: isize) {", "    fn wait(&mut self, h: isize, ticket: probe::Token) -> i64 {")
edit("src/frame_clock.rs", """                self.resolve(m);
            }
            if let Some(o)""", """                probe::clock(ticket, "resolve_begin", 0);
                self.resolve(m);
                probe::clock(ticket, "resolve_end", 0);
            }
            if let Some(o)""")
edit("src/frame_clock.rs", """                if o.WaitForVBlank().is_ok() {""", """                probe::clock(ticket, "vblank_begin", 0);
                let waited = o.WaitForVBlank();
                probe::clock(ticket, "vblank_end", waited.as_ref().err().map_or(0, |e| e.code().0 as i64));
                if waited.is_ok() {""")
edit("src/frame_clock.rs", """                    if self.fast_returns < 3 {
                        return;
                    }""", """                    if self.fast_returns < 3 {
                        return 1;
                    }
                    probe::clock(ticket, "fast_vblank_fallback", self.fast_returns as i64);""")
edit("src/frame_clock.rs", """            let _ = DwmFlush();
            if start.elapsed() < Duration::from_millis(1) {
                thread::sleep(Duration::from_millis(8));
            }
        }
    }""", """            probe::clock(ticket, "dwm_begin", 0);
            let flushed = DwmFlush();
            probe::clock(ticket, "dwm_end", flushed.as_ref().err().map_or(0, |e| e.code().0 as i64));
            if start.elapsed() < Duration::from_millis(1) {
                probe::clock(ticket, "fallback_sleep_begin", 0);
                thread::sleep(Duration::from_millis(8));
                probe::clock(ticket, "fallback_sleep_end", 0);
                return 3;
            }
        }
        2
    }""")

edit("src/window.rs", "unsafe fn advance(h: HWND) {", """unsafe fn advance(h: HWND) {
    let _advance = crate::frame_probe::span("advance_begin", "advance_end");""")
edit("src/window.rs", """        if !u.ticking {
            return false;
        }""", """        if !u.ticking {
            crate::frame_probe::mark("advance_skipped", 1);
            return false;
        }""")
edit("src/window.rs", """        u.ticking = u.scene.step(dt, u.reduced);""", """        let step = crate::frame_probe::span("step_begin", "step_end");
        u.ticking = u.scene.step(dt, u.reduced);
        step.end(u.ticking as i64);""")
edit("src/window.rs", """    refresh(h);
    UpdateWindow(h);
}
unsafe fn command""", """    let refresh_span = crate::frame_probe::span("refresh_begin", "refresh_end");
    refresh(h);
    drop(refresh_span);
    let _update = crate::frame_probe::span("update_begin", "update_end");
    UpdateWindow(h);
}
unsafe fn command""")
edit("src/window.rs", """        WM_PAINT => {
            let mut ps""", """        WM_PAINT => {
            let _paint = crate::frame_probe::paint_scope();
            let mut ps""")
edit("src/window.rs", """        FRAME => {
            if with""", """        FRAME => {
            let _frame = crate::frame_probe::scope(crate::frame_probe::Token { generation: w, ticket: l as usize }, "frame_enter", "frame_exit", 0);
            if with""")
edit("src/window.rs", """        WM_TIMER if w == TICK => {
            advance(h);""", """        WM_TIMER if w == TICK => {
            let _timer = crate::frame_probe::scope(crate::frame_probe::token(0), "timer_enter", "timer_exit", 0);
            advance(h);""")
edit("src/window.rs", """        WM_DESTROY => {
            edge_host::finish();""", """        WM_DESTROY => {
            crate::frame_probe::mark("window_destroy", 0);
            edge_host::finish();""")
edit("src/window.rs", """            Run::Interactive | Run::Windowed | Run::EdgeDock => {
                with""", """            Run::Interactive | Run::Windowed | Run::EdgeDock => {
                crate::frame_probe::mark("interactive_begin", 0);
                with""")
edit("src/window.rs", """                telemetry::finish("dxgi");""", """                crate::frame_probe::mark("backend_dxgi", 0);
                telemetry::finish("dxgi");""")
edit("src/window.rs", """    if v.w < 1 || v.h < 1 {""", """    crate::frame_probe::mark("backend_gdi", 0);
    if v.w < 1 || v.h < 1 {""")

edit("src/live/mod.rs", """    pub fn draw(&mut self, v: View, c: Chrome<'_>, submit: bool) -> Result<(), String> {
        unsafe {""", """    pub fn draw(&mut self, v: View, c: Chrome<'_>, submit: bool) -> Result<(), String> {
        let _draw = crate::frame_probe::span("draw_begin", "draw_end");
        unsafe {""")
edit("src/live/mod.rs", """                return Ok(());
            }
            self.resize""", """                crate::frame_probe::mark("draw_skipped", 1);
                return Ok(());
            }
            let resize = crate::frame_probe::span("resize_begin", "resize_end");
            self.resize""")
edit("src/live/mod.rs", """.map_err(fail)?;
            if !self
                .bg""", """.map_err(fail)?;
            drop(resize);
            if !self
                .bg""")
edit("src/live/mod.rs", """                let size = wh(v.dpi);
                let pixels = backdrop""", """                let _background = crate::frame_probe::span("background_begin", "background_end");
                let size = wh(v.dpi);
                let pixels = backdrop""")
edit("src/live/mod.rs", """                self.optics.draw_resident(bounds, v.dpi, c.mode)?;""", """                let _material = crate::frame_probe::span("material_begin", "material_end");
                self.optics.draw_resident(bounds, v.dpi, c.mode)?;""")
edit("src/live/mod.rs", """            self.painter.draw(v, c, back).map_err(fail)?;
            if submit {
                let hr = self.swap.Present(0, DXGI_PRESENT(0));""", """            let painter = crate::frame_probe::span("painter_begin", "painter_end");
            self.painter.draw(v, c, back).map_err(fail)?;
            drop(painter);
            if submit {
                let present = crate::frame_probe::span("present_begin", "present_end");
                let hr = self.swap.Present(0, DXGI_PRESENT(0));
                present.end(hr.0 as i64);""")
edit("src/live/mod.rs", """                hr.ok().map_err(fail)?;
            }
            Ok(())""", """                hr.ok().map_err(fail)?;
            } else {
                crate::frame_probe::mark("present_skipped", 1);
            }
            Ok(())""")
edit("src/live/paint.rs", """        let end = self.ctx.EndDraw(None, None);""", """        let end_draw = crate::frame_probe::span("end_draw_begin", "end_draw_end");
        let end = self.ctx.EndDraw(None, None);
        end_draw.end(end.as_ref().err().map_or(0, |e| e.code().0 as i64));""")

edit("src/telemetry.rs", """pub fn phase(n: usize) {
    present::phase(n);""", """pub fn phase(n: usize) {
    crate::frame_probe::phase(n);
    present::phase(n);""")
edit("src/telemetry/present.rs", """pub(crate) fn sample(swap: &IDXGISwapChain1, present_hr: HRESULT) {
    enabled(|t| unsafe {""", """pub(crate) fn sample(swap: &IDXGISwapChain1, present_hr: HRESULT) {
    let _sample = crate::frame_probe::span("sample_begin", "sample_end");
    let mut enabled_here = false;
    enabled(|t| unsafe {
        enabled_here = true;""")
edit("src/telemetry/present.rs", """            t.omitted += 1;
            return;""", """            t.omitted += 1;
            crate::frame_probe::mark("queries_skipped", 2);
            return;""")
edit("src/telemetry/present.rs", """            (
                swap.GetLastPresentCount().ok(),
                Some(
                    swap.GetFrameStatistics(&mut s)
                        .map(|_| s)
                        .map_err(|e| e.code()),
                ),
            )
        } else {
            (None, None)
        };""", """            let last_span = crate::frame_probe::span("last_present_begin", "last_present_end");
            let last = swap.GetLastPresentCount();
            last_span.end(last.as_ref().err().map_or(0, |e| e.code().0 as i64));
            let stats_span = crate::frame_probe::span("frame_stats_begin", "frame_stats_end");
            let stats = swap.GetFrameStatistics(&mut s);
            stats_span.end(stats.as_ref().err().map_or(0, |e| e.code().0 as i64));
            if let Ok(n) = &last { crate::frame_probe::mark("reported_present_count", *n as i64); }
            if stats.is_ok() {
                crate::frame_probe::mark("reported_stats_count", s.PresentCount as i64);
                crate::frame_probe::mark("reported_refresh_count", s.PresentRefreshCount as i64);
            }
            (last.ok(), Some(stats.map(|_| s).map_err(|e| e.code())))
        } else {
            crate::frame_probe::mark("queries_skipped", 3);
            (None, None)
        };""")
edit("src/telemetry/present.rs", """            stats,
        });
    });
}""", """            stats,
        });
    });
    if !enabled_here { crate::frame_probe::mark("queries_skipped", 1); }
}""")


def patched(before: dict[str, bytes], payload: bytes) -> dict[str, bytes]:
    """Apply replacements in memory after checking every fixed preimage."""
    if set(before) != set(EDITS):
        raise ValueError("fixed source members differ")
    expected = json.loads(Path(__file__).with_name("base_sha256.json").read_text(encoding="utf-8"))
    if set(expected) != set(EDITS):
        raise ValueError("preimage manifest members differ")
    result = {}
    for path, edits in EDITS.items():
        raw = before[path]
        if hashlib.sha256(raw).hexdigest() != expected[path]:
            raise ValueError(f"fixed source preimage mismatch: {path}")
        text = raw.decode("utf-8", errors="strict")
        for old, new in edits:
            # Both resource version strings are deliberately replaced together.
            count = 2 if path.endswith("dock.rc") and old == '"@VERSION@\\0"' else 1
            if text.count(old) != count:
                raise ValueError(f"patch anchor count differs: {path}")
            text = text.replace(old, new)
        result[path] = text.encode("utf-8")
    result[DOCK + "src/frame_probe.rs"] = payload
    return result


def unified_patch(before: dict[str, bytes], after: dict[str, bytes]) -> bytes:
    chunks = []
    for path in sorted(after):
        chunks.extend(difflib.unified_diff(
            before.get(path, b"").decode("utf-8").splitlines(keepends=True),
            after[path].decode("utf-8").splitlines(keepends=True),
            fromfile="a/" + path if path in before else "/dev/null", tofile="b/" + path))
    return "".join(chunks).encode("utf-8", errors="strict")


def scheduling_invariants(before: dict[str, bytes], after: dict[str, bytes]) -> dict:
    """Verify the actual fixed snapshot, without pretending tracing is cost free."""
    def text(mapping, suffix):
        return mapping[DOCK + suffix].decode("utf-8")
    def section(value, start, end):
        if value.count(start) != 1 or value.count(end) != 1:
            raise ValueError("scheduling invariant section is ambiguous")
        return value.split(start, 1)[1].split(end, 1)[0]
    old_clock, new_clock = text(before, "src/frame_clock.rs"), text(after, "src/frame_clock.rs")
    old_window, new_window = text(before, "src/window.rs"), text(after, "src/window.rs")
    checks = {
        "gate_impl_unchanged": section(old_clock, "impl Gate {", "pub struct FrameClock") == section(new_clock, "impl Gate {", "pub struct FrameClock"),
        "animate_unchanged": section(old_window, "unsafe fn animate(h: HWND) {", "unsafe fn advance(h: HWND) {") == section(new_window, "unsafe fn animate(h: HWND) {", "unsafe fn advance(h: HWND) {"),
    }
    for literal in ("Duration::from_secs(2)", "Duration::from_millis(1)", "Duration::from_millis(8)",
                    "s.generation.wrapping_add(1)", "s.output_epoch.wrapping_add(1)"):
        checks["clock_" + literal] = old_clock.count(literal) == new_clock.count(literal) > 0
    for literal in ("let now = Instant::now();\n        let dt = (now - u.last).as_secs_f32();\n        u.last = now;",
                    "u.scene.step(dt, u.reduced)", "SetTimer(h, TICK, 16, None)"):
        checks["window_" + literal.splitlines()[0]] = old_window.count(literal) == new_window.count(literal) > 0
    for suffix, literal in (("src/live/mod.rs", "self.swap.Present(0, DXGI_PRESENT(0))"),
                            ("src/telemetry/present.rs", "swap.GetLastPresentCount()"),
                            ("src/telemetry/present.rs", "swap.GetFrameStatistics(&mut s)")):
        checks[literal] = text(before, suffix).count(literal) == text(after, suffix).count(literal) == 1
    if not all(checks.values()):
        raise ValueError("frame policy invariant changed")
    return {"gate_impl_unchanged": True, "animate_unchanged": True,
            "dt_and_timer_policy_unchanged": True, "wait_constants_unchanged": True,
            "present_and_query_call_counts_unchanged": True}
