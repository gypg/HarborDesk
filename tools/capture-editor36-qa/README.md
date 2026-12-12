# Capture editor 37 QA

This directory is the exclusive QA area for the .37 capture-editor work.
The Rust implementation and its 69 crate all-target tests are ready for the
mainline integration review. Independent-Station native clipboard qualification
is pending; the overall goal/P5 exit remains open.

Run each permitted crate separately from the private copy; `--all-targets`
includes unit, integration, and binary targets and excludes doc-tests:

```powershell
$env:RUST_TEST_THREADS = '2'
$rustRoot = (rustc --print sysroot).Trim()
$env:CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_LINKER = Join-Path $rustRoot `
  'lib/rustlib/x86_64-pc-windows-msvc/bin/rust-lld.exe'
$env:RUSTFLAGS = '-C linker-flavor=lld-link'
cargo test --offline --locked -j2 -p harbor-capture-editor --all-targets -- --test-threads=2
cargo test --offline --locked -j2 -p harbor-capture-panel --all-targets -- --test-threads=2
cargo build --offline --locked -j2 -p harbor-capture-panel --bin capture-panel-self-check
```

When Station creation is available, the clipboard check creates a new
noninteractive Window Station and a private Desktop, then starts a suspended
self-check child on the explicit
`station\desktop` binding. The child is assigned to a kill-on-close Job before
resume and verifies actual process-station and thread-desktop names against
the runner's GUID-tagged environment values before it creates a window or
opens/empties the clipboard. The pending native exercise focuses its own EDIT, dispatches
Ctrl+C through the production message router and actual control, checks the
selected Unicode CF_UNICODETEXT payload, confirms the image-copy port was not
called, and routes EDIT-focused Ctrl+S through pending-text commit and the
injected PNG chooser. The chooser checks committed pixels at entry; the output
PNG must exactly match the prior text preview. Only this fixture is made visible
inside the noninteractive station to establish real EDIT focus. Thread keyboard
state is saved/restored around each shortcut; no global input is injected.
The runner restores its own original station;
its original thread desktop is never changed. Host clipboard observation is
limited to before/after sequence numbers; no host clipboard content is read.
If the actual station, desktop, GUID, or noninteractive-station flag cannot be
verified, the child exits before clipboard mutation:

```powershell
python tools/capture-editor36-qa/clipboard_private_desktop.py `
  target/debug/capture-panel-self-check.exe
```

Child waits use a 120-second deadline; termination reaping is limited to five
seconds per attempt. Pipe output uses PeekNamedPipe with a five-second EOF
deadline and a 1 MiB log cap. Before closing the kill-on-close Job, the runner
queries JobObjectBasicAccountingInformation and requires ActiveProcesses=0.
Residual descendants cause forced cleanup and a failing result even if the
direct child returned zero. The final JSON records natural_exit, forced_cleanup,
Job accounting/closure, Station/Desktop closure and restoration, pipe EOF and
host sequence observations. Runner tests cover both mocked failure paths and
actual Windows Job/pipe objects:

```powershell
python -m unittest discover -s tools/capture-editor36-qa `
  -p test_clipboard_private_desktop.py -v
```

The previous `clipboard-private-desktop-final.log` is retained as historical
evidence of its successful roundtrip only. Its `"clipboard_isolated":true`
label was incorrect: that earlier runner created a separate Desktop inside the
host Window Station, so its clipboard was shared with the host. It must not be
used as evidence of isolated clipboard testing. The corrected runner emits
`host_clipboard_sequence_before` and `host_clipboard_sequence_after` without
reading clipboard data.

The current machine/process context has not met the independent-Station
creation prerequisite. `clipboard-station37-attempt1.log` records
`CreateWindowStationW failed: 5` and runner exit 1 before child launch. The
worker's access-mask experiments are retained in `station-permissions37.log`.
Mainline subsequently reported that flags=0 with ALL_ACCESS, minimum access
0x32E, and MAXIMUM_ALLOWED also returned 5; its own Job UIRestrictions were 0,
TokenElevationType was 3, integrity was 8192, AppContainer was 0, and Session
was 3. These mainline values are supplied observations, not another worker run.
They do not establish a successful elevated-token path.

Station diagnostics, Cargo, GUI, and further elevation attempts have stopped.
`run-station37.ps1` is retained without being rerun. Dual matching GUID names,
the invisible-Station requirement, Job ActiveProcesses=0 before close, and
bounded failure cleanup remain intact. Actual native EDIT-selected Ctrl+C,
EDIT-focused Ctrl+S commit-before-save, isolated DIB/PNG clipboard roundtrip,
and the positive natural-exit/Station/Desktop cleanup receipt are pending.
No independent-Station clipboard copy has passed on this worker. There is no
fallback to a Desktop in shared WinSta0.

Existing `test-editor37.log` records 46 passed / 0 failed / exit 0 and
`test-panel37.log` records 23 passed / 0 failed / exit 0 (plus a zero-test binary
target). Both use --all-targets, exclude doc-tests, and ran with -j2 and two
libtest threads. No Cargo rerun is part of this closeout. The latest Python-only
rerun in `test-python37-final.log` passed 8 tests with exit 0 in 0.054 seconds;
its eight tests include six
mocked contracts and two real Windows Job/pipe-object contracts, with no
Station creation, clipboard writes, or GUI.

`source-hashes37.json` contains the complete permitted-source hashes, the
base/new hashes for the whitelist changes, raw test-log hashes and counts, and
the pending qualification status. Rust-byte readback compares every previously
handed-off changed Rust file against its recorded SHA256 and checks all crate
source timestamps against the corresponding successful test log. The original
test logs did not embed source hashes; this closeout adds a readback record
without rerunning or relabeling those tests.
`rust-source-readback37.json` records all 13 previously handed-off changed Rust
files matching their prior SHA256, all 26 crate files preceding their successful
test logs, and the source snapshot used for the final Python-only rerun.

Source references read before this change (project root
`F:/project/codex/rust桌面美化`):

- `01-桌面外观参考源码（Lume）/Lumedesktop-main/native-rebuild/platform/windows/screenshot/screenshot_image.cpp:158-181`:
  complete bottom-up DIB allocation before Open/Empty/SetClipboardData; ownership transfer on success.
- `01-桌面外观参考源码（Lume）/Lumedesktop-main/native-rebuild/tests/unit/island_tools_test.cpp:634-648`:
  independent noninteractive Window Station/Desktop lifecycle, restoration and closure.
- `02-桌面功能参考源码（GlassBoard）/GlassBoard-Source-main/src/GlassBoard/IslandClipboard.cs:481-507`:
  separate native text/image writeback. This section has no Station isolation runner.
