# HarborDesk Music Panel

`harbor-music-panel` provides `run() -> Result<(), String>` for the profile-local
Chinese Win32 music queue window. The stable window class is
`HarborDesk.MusicPanel.v1`.

## Native controls

| ID | Control |
| ---: | --- |
| 5801 | Queue list |
| 5802 | Refresh |
| 5803 | Add multiple local audio files |
| 5804 | Remove selected queue entry only |
| 5805 | Play selected track |
| 5806 | Pause / resume |
| 5807 | Previous track |
| 5808 | Next track |
| 5809 | Status text |
| 5810 | Current track text |
| 5811 | Queue heading |
| 5812 | Current-track heading |
| 5813 | 桌面歌词 / desktop lyrics toggle |

All command buttons and the queue list are reachable by Tab. With the queue
focused, Enter plays the selection and Delete removes it from the queue.
Ctrl+O adds files, Ctrl+Left/Right navigates, Ctrl+Space toggles pause, and
Ctrl+L toggles desktop lyrics. The lyrics button also supports Enter / Space.
The multi-file picker does not change the working directory or add entries to
Recent.

Playback is delegated to `harbor-music-playback`, and the queue's stable IDs,
insertion order, refresh, and remove-only behavior are provided by
`harbor-music-library`. The UI polls decoder events only while loading or
playing; pause and idle stop the timer. Failed tracks are attempted at most
once per bounded pass through the queue.

## Desktop lyrics

The user opens the non-modal `HarborDesk.MusicLyricsWindow.v1` surface with
button 5813 or Ctrl+L. It uses the music panel's GUI thread and message pump,
shows without activating, and reads the active playback track's same-name
`.lrc` through `harbor-music-lyrics`. Selecting a different row without playing
it leaves lyrics attached to the audible track. Ctrl+L also works while the
lyrics window has focus; Escape and its close button dismiss it.

Only a visible surface loads lyrics or samples `Playback::position_ms()`.
Loading, missing lyrics, no valid timestamps, and encoding/read errors have
distinct text. Bad LRC input leaves audio playback running. One active track's
parsed result, missing-file result, or error is cached in memory across toggles;
ticks do not rescan directories or reopen the sidecar. A later track switch
invalidates this single-track cache on the user's next explicit open. UTF-8,
BOM/UTF-16 and offset/timestamp handling follow the lyrics library; simultaneous
cues are shown together in source order.

The existing Loading/Playing timer drives visible lyrics from the media clock.
The current cue interval is reused until the next timestamp or a backward
seek. Pause updates the hint and samples the position once, then stops the
timer; resume continues from the backend position. No lyrics timer is added.
Identical snapshots do not rewrite native text. Playback changes, including
natural advance and replaying the same track, close the floating surface;
the user can explicitly reopen it for the new playback. Closing the music
window destroys the owned lyrics window and releases audio.

The second row's fourth button slot holds 5813. The existing 5801–5812 controls,
queue refresh algorithm, scroll-anchor preservation, and queue file format
remain unchanged. Opening, closing and ticking lyrics do not write the queue,
LRC, or media files.

Run the isolated model/native contract tests from the repository root with:

```powershell
cargo test --offline -p harbor-music-panel
```

`self_check()` uses temporary queue data and locally generated silent WAV
fixtures. On Windows it also runs a hidden/off-screen integration check for
real backend-position lyric changes, pause/resume with no paused timer, cached
LRC after a temporary fixture rename, missing/bad/untimed lyrics, Tab and
Enter/Space/Ctrl+L, a 64-row queue's scroll anchor, source changes, and owned
window release without `WM_QUIT`. Media and LRC reads use these temporary
fixtures.

For an isolated build while the main workspace is being integrated, copy this
crate and its sibling music dependencies into a temporary workspace,
remove only the copied standalone `[workspace]` declarations, and run
`cargo test --offline -p harbor-music-panel` there with a separate target.
