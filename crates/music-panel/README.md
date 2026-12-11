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

All command buttons and the queue list are reachable by Tab. With the queue
focused, Enter plays the selection and Delete removes it from the queue.
Ctrl+O adds files, Ctrl+Left/Right navigates, and Ctrl+Space toggles pause.
The multi-file picker does not change the working directory or add entries to
Recent.

Playback is delegated to `harbor-music-playback`, and the queue's stable IDs,
insertion order, refresh, and remove-only behavior are provided by
`harbor-music-library`. The UI polls decoder events only while loading or
playing; pause and idle stop the timer. Failed tracks are attempted at most
once per bounded pass through the queue.

Run the isolated model/native contract tests from the repository root with:

```powershell
cargo test --offline -p harbor-music-panel
```

`self_check()` uses temporary queue data and locally generated silent WAV
fixtures; it does not open the user's music library.
