# HarborDesk Moments widget

Standalone Win32 presentation window for the local photo/video library. The
window class is `HarborDesk.Moments.v1`; stable child IDs are exported from
`harbor_moments_widget::control_ids` starting at `5601`.

## Public entry points

```rust
harbor_moments_widget::run()?;
harbor_moments_widget::run_with_files(&paths)?;
harbor_moments_widget::self_check()?;
# Ok::<(), String>(())
```

`run_with_files` imports only the explicitly supplied paths. The Add button
opens the native multi-select file dialog, and the window accepts files through
`WM_DROPFILES`; it does not search folders for media. Supported paths and the
profile-local list are owned by `harbor-moments-library`.

## Window behavior

- Native list and Add, Previous, Next, Pause/Play, and Remove buttons are
  keyboard-focusable and work through standard Tab/Enter/Space interaction.
- `Ctrl+O` opens the native file picker; `Ctrl+Shift+Space` toggles playback.
- Remove deletes only the selected library entry. It never removes the media
  file.
- Photos advance every eight seconds when multiple items are listed. A video
  advances to the next item after one completed loop; a single video loops.
  Playback and the photo interval pause while paused or minimized.
- The view paints decoded BGRA frames with a centered cover crop from
  `harbor_moments_playback::source_crop`.
- The native **组件** menu provides five scale choices and position locking.
  Preferences use `Kind::Moments`; position and layout state remain under the
  Moments profile directory.
- Closing the window stops its timer, disables file-drop acceptance, and drops
  the playback controller and its worker.

## Verification

```powershell
cargo test --manifest-path crates/moments-widget/Cargo.toml --offline --locked
cargo check --manifest-path crates/moments-widget/Cargo.toml `
  --target x86_64-pc-windows-msvc --offline --locked
```

The native self-check creates a hidden window and temporary profile, then
checks the real controls, list selection, previous/next, all five layout menu
choices, the system move lock, pause/resume, and removal without touching user
media or profile data.
