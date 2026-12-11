"""Apply only to a pristine copy of the pinned R2 instrumented .26 source."""
from pathlib import Path
import sys

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent/'present-admission-probe'))
from build_admission import rewrite, R2_PATCH, base

IDENTITY = base.IDENTITY.replace('FRAME-STAGE-PROBE', 'LATENCY-SLOT-EXPERIMENT')
BINARY = 'HarborDock-latency-slot-experiment.exe'


def overlay(crate):
    main, live, win = (crate/'src'/p for p in ('main.rs', 'live/mod.rs', 'window.rs'))
    cargo = crate/'Cargo.toml'
    rewrite(main, [('FRAME-STAGE-PROBE diagnostic source=', 'LATENCY-SLOT-EXPERIMENT diagnostic source=')])
    rewrite(cargo, [('"Win32_System_LibraryLoader",', '"Win32_Security", "Win32_System_Threading", "Win32_System_LibraryLoader",')])
    rewrite(live, [
        ('mod artwork;', 'mod artwork;\npub(crate) mod permit;'),
        ('pub struct Live {', '''pub struct Live {
    // Dropped before the swap chain, also on device rebuild and draw failure.
    permit: Option<permit::Permit>,
    flags: DXGI_SWAP_CHAIN_FLAG,
    pending: bool,
    pub(crate) last_submitted_revision: Option<i64>,'''),
        ('        dx.SetMaximumFrameLatency(1)?;', '''        let slot = match std::env::var("HARBORDOCK_SLOT_MODE").as_deref() {
            Ok("slot") => true,
            Ok("control") | Err(std::env::VarError::NotPresent) => false,
            _ => return Err(windows::core::Error::new(windows::Win32::Foundation::E_INVALIDARG, "invalid slot mode")),
        };
        if !slot { dx.SetMaximumFrameLatency(1)?; }
        let flags = if slot { DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT } else { DXGI_SWAP_CHAIN_FLAG(0) };'''),
        ('                BufferCount: 2,', '                BufferCount: 2,\n                Flags: flags.0 as u32,'),
        ('        Ok(Self {\n            optics,', '''        let permit = if slot {
            let s: IDXGISwapChain2 = swap.cast()?;
            s.SetMaximumFrameLatency(1)?;
            if s.GetMaximumFrameLatency()? != 1 || s.GetDesc1()?.Flags != flags.0 as u32 {
                return Err(windows::core::Error::new(windows::Win32::Foundation::E_FAIL, "swap chain flags/depth mismatch"));
            }
            let handle = s.GetFrameLatencyWaitableObject();
            Some(permit::Permit::from_owned(hwnd.0 as isize, handle.0 as isize)
                .map_err(|e| windows::core::Error::new(windows::Win32::Foundation::E_FAIL, e))?)
        } else { None };
        crate::frame_probe::mark("slot_chain", slot as i64);
        Ok(Self {
            permit, flags, pending: false, last_submitted_revision: None,
            optics,'''),
        ('                DXGI_SWAP_CHAIN_FLAG(0),', '                self.flags,'),
        ('            let target: IDXGISurface', '''            if self.permit.is_some() && self.swap.GetDesc1()?.Flags != self.flags.0 as u32 {
                return Err(windows::core::Error::new(windows::Win32::Foundation::E_FAIL, "lost waitable flag after resize"));
            }
            let target: IDXGISurface'''),
        ('    /// `submit=false`', '''    pub(crate) fn needs_repaint(&self, token: usize) -> bool {
        self.pending && self.permit.as_ref().is_some_and(|p| p.needs_repaint(token))
    }
    // Only called by the explicitly requested, noninteractive semaphore check.
    pub(crate) fn install_fixture(&mut self, p: permit::Permit) -> Result<(), String> {
        if self.permit.is_none() { return Err("fixture requires a waitable chain".into()); }
        self.permit = Some(p);
        self.pending = false;
        crate::frame_probe::mark("slot_fixture", 1);
        Ok(())
    }
    /// `submit=false`'''),
        ("submit: bool) -> Result<(), String>", "submit: bool, revision: i64) -> Result<bool, String>"),
        ('                return Ok(());\n            }\n            let resize', '''                return Ok(false);
            }
            let resize'''),
        ('            drop(resize);', '''            drop(resize);
            // Resize before admission; no pixel generation or presentation while deferred.
            if let Some(p) = self.permit.as_ref().filter(|_| submit) {
                if !p.admit().map_err(|e| p.fault_reason().unwrap_or(e))? {
                    self.pending = true;
                    crate::frame_probe::mark("slot_defer", revision);
                    return Ok(false);
                }
                self.pending = false;
                crate::frame_probe::mark("slot_admit", revision);
            }'''),
        ('                hr.ok().map_err(fail)?;', '''                hr.ok().map_err(fail)?;
                if hr.0 != 0 { crate::frame_probe::mark("slot_status", hr.0 as i64); return Ok(false); }
                self.last_submitted_revision = Some(revision);
                crate::frame_probe::mark("slot_submitted", revision);'''),
        ('            Ok(())\n        }\n    }\n    /// One explicit', '            Ok(true)\n        }\n    }\n    /// One explicit'),
    ])
    rewrite(win, [
        ('mod startup_pref;', 'mod startup_pref;\nmod slot_check;'),
        ('struct Ui {', 'struct Ui {\n    slot_revision: i64,'),
        ('        let state = Ui {', '        let state = Ui {\n            slot_revision: 0,'),
        ('fn live_paint(v: View, submit: bool) -> Option<Result<(), String>>',
         'fn live_paint(v: View, submit: bool) -> Option<Result<bool, String>>'),
        ('                submit,\n', '                submit, u.slot_revision,\n'),
        ('unsafe fn render_to(dc: HDC, v: View) -> Result<(), String> {', 'fn handled_by_dxgi(v: View) -> bool {'),
        ('            Ok(()) => {\n                crate::frame_probe::mark("backend_dxgi", 0);\n                telemetry::finish("dxgi");\n                return Ok(());', '''            Ok(submitted) => {
                if submitted {
                    crate::frame_probe::mark("backend_dxgi", 0);
                    telemetry::finish("dxgi");
                }
                return true;'''),
        ('            Err(e) => {\n                with(|u| {\n                    u.live = None;', '''            Err(e) => {
                crate::frame_probe::mark("slot_fault", 1);
                with(|u| {
                    u.live = None;'''),
        ('    crate::frame_probe::mark("backend_gdi", 0);\n    if v.w < 1 || v.h < 1 {\n        return Ok(());\n    }', '''    false
}
unsafe fn render_to(dc: HDC, v: View) -> Result<bool, String> {
    if handled_by_dxgi(v) || v.w < 1 || v.h < 1 { return Ok(false); }
    crate::frame_probe::mark("backend_gdi", 0);'''),
        ('        return paint(dc, v, false);\n    }\n    let bmp', '        return paint(dc, v, false).map(|_| true);\n    }\n    let bmp'),
        ('        return paint(dc, v, false);\n    }\n    let old', '        return paint(dc, v, false).map(|_| true);\n    }\n    let old'),
        ('    if res.is_ok() {\n        BitBlt(dc, 0, 0, v.w, v.h, mem, 0, 0, SRCCOPY);\n    }', '    let painted = res.is_ok() && BitBlt(dc, 0, 0, v.w, v.h, mem, 0, 0, SRCCOPY) != 0;'),
        ('    res\n}\nunsafe fn refresh', '    res.map(|_| painted)\n}\nunsafe fn refresh'),
        ('        telemetry::pose(u.scene.width, u.scene.hot);', '''        u.slot_revision += 1;
        crate::frame_probe::mark("slot_pose", u.slot_revision);
        telemetry::pose(u.scene.width, u.scene.hot);'''),
        ('            if let Err(e) = render_to(dc, view(h)) {', '            let outcome = render_to(dc, view(h));\n            if let Err(ref e) = outcome {'),
        ('            telemetry::finish("gdi");', '            if matches!(outcome, Ok(true)) { telemetry::finish("gdi"); }'),
        ('        FRAME => {', '''        crate::live::permit::READY_MSG => {
            let wanted = with(|u| !u.display.suspended && !u.edge.as_ref().is_some_and(|e| e.yielded)
                && u.live.as_ref().is_some_and(|live| live.needs_repaint(w))).unwrap_or(false);
            if wanted && IsIconic(h) == 0 {
                crate::frame_probe::mark("slot_wake", 1);
                // The deferred WM_PAINT was validated. Draw the current scene, without
                // another spring step, invalidation loop, or reusing an earlier buffer.
                if !handled_by_dxgi(view(h)) { InvalidateRect(h, null(), 0); }
            } else { crate::frame_probe::mark("slot_stale", 1); }
            0
        }
        FRAME => {'''),
        ('                u.clock.take();\n', '                u.clock.take();\n                u.live.take();\n'),
        ('            Run::Check => hidden(h, None),', '''            Run::Check if std::env::var_os("HARBORDOCK_SLOT_SELFTEST").as_deref() == Some(std::ffi::OsStr::new("1")) => slot_check::run(h),
            Run::Check => hidden(h, None),'''),
    ])
    generated = {crate/'src/live/permit.rs': HERE/'permit.rs', crate/'src/live/permit_tests.rs': HERE/'permit_tests.rs',
                 crate/'src/window/slot_check.rs': HERE/'slot_check.rs'}
    for dst, src in generated.items():
        with dst.open('xb') as f:
            f.write(src.read_bytes())
    # In the standalone fixture lib `tests` is the root test module. The child
    # must target its fully qualified name when linked into the actual Dock bin.
    rewrite(crate/'src/live/permit_tests.rs', [('"tests::foreign_window_child"', '"live::permit::tests::foreign_window_child"')])
    return [main, live, win, cargo, *generated]
