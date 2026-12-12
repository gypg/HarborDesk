"""Exact diagnostic overlay on the frozen .26 commit, never the working product."""
from __future__ import annotations
import difflib
from pathlib import Path

COMMIT = '876345d1ad51e91e0d53dcca6eb12c2ecc3acede'
PREFIX = 'crates/dock-preview/src/'
EDITS = tuple(PREFIX + x for x in ('main.rs', 'window.rs', 'window/edge_host.rs', 'live/mod.rs', 'live/paint.rs'))
ADDITIONS = {'marker.rs': 'marker.rs', 'correlation.rs': 'correlation.rs', 'window/correlation_check.rs': 'correlation_check.rs'}


def once(text, old, new):
    if text.count(old) != 1:
        raise ValueError('frozen_source_anchor_mismatch')
    return text.replace(old, new, 1)


def patched(before: dict[str, bytes], tool: Path) -> dict[str, bytes]:
    after = {}
    p = PREFIX + 'main.rs'
    t = before[p].decode('utf-8')
    t = once(t, 'mod live;', 'mod live;\nmod marker;\nmod correlation;')
    at = t.index('\nfn main() {')
    t = t[:at] + '''
fn main() {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if let Err(e) = correlation::entry(&args) {
        eprintln!("owned-frame diagnostic failed: {e}");
        std::process::exit(1);
    }
}
'''
    after[p] = t.encode()
    p = PREFIX + 'window.rs'; t = before[p].decode()
    t = once(t, 'mod appearance_pref;', 'mod appearance_pref;\nmod correlation_check;')
    t = once(t, '    DisplayCheck,', '    DisplayCheck,\n    CorrelationCheck,')
    t = once(t, '            Run::Check => hidden(h, None),', '            Run::CorrelationCheck => correlation_check::check(h),\n            Run::Check => hidden(h, None),')
    t = once(t, '        WM_DESTROY => {', '        WM_MOUSEACTIVATE => MA_NOACTIVATE as isize,\n        WM_DESTROY => {')
    after[p] = t.encode()
    p = PREFIX + 'window/edge_host.rs'
    after[p] = once(before[p].decode(), 'fn parts(v: View, scene: &Scene)', 'pub(super) fn parts(v: View, scene: &Scene)').encode()
    p = PREFIX + 'live/paint.rs'; t = before[p].decode()
    t = once(t, 'back: &Back) -> Result<()>', 'back: &Back, stamp: &mut crate::correlation::Stamp) -> Result<()>')
    t = once(t, '        let end = self.ctx.EndDraw(None, None);', '        crate::correlation::draw(&self.ctx, &self.brush, stamp);\n        let end = self.ctx.EndDraw(None, None);')
    after[p] = t.encode()
    p = PREFIX + 'live/mod.rs'; t = before[p].decode()
    t = once(t, 'pub struct Live {', 'pub struct Live {\n    owned_hwnd: isize,')
    t = once(t, '        Ok(Self {\n            optics,', '        Ok(Self {\n            owned_hwnd: hwnd.0 as isize,\n            optics,')
    t = once(t, '            self.painter.draw(v, c, back).map_err(fail)?;', '''            let mut stamp = crate::correlation::begin(self.owned_hwnd, v)?;
            self.painter.draw(v, c, back, &mut stamp).map_err(fail)?;
            crate::correlation::read(&mut stamp, &self.painter.ctx, &self.swap, self.optics.device(), v)?;
            let mut owned_present_hr = None;''')
    t = once(t, '                let hr = self.swap.Present(0, DXGI_PRESENT(0));', '                stamp.present_begin_qpc = Some(crate::correlation::qpc());\n                let hr = self.swap.Present(0, DXGI_PRESENT(0));\n                stamp.present_end_qpc = Some(crate::correlation::qpc());')
    t = once(t, '                crate::telemetry::present::sample(&self.swap, hr);', '                owned_present_hr = Some(hr.0);\n                crate::telemetry::present::sample(&self.swap, hr);')
    t = once(t, '            Ok(())\n        }\n    }\n    /// One explicit readback', '            crate::correlation::finish(stamp, v, owned_present_hr)?;\n            Ok(())\n        }\n    }\n    /// One explicit readback')
    after[p] = t.encode()
    for target, source in ADDITIONS.items():
        after[PREFIX + target] = (tool / source).read_bytes()
    return after


def patch_bytes(before, after):
    rows = []
    for name, data in sorted(after.items()):
        old = before.get(name, b'').decode().splitlines(keepends=True)
        rows.extend(difflib.unified_diff(old, data.decode().splitlines(keepends=True),
                    fromfile='a/' + name if name in before else '/dev/null', tofile='b/' + name))
    return ''.join(rows).encode('utf-8')
