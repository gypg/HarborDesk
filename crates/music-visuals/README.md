# Optional Music Visual Runtime

`harbor-music-visuals` runs the sourced lyric scenes in the configured Edge
process. It accepts timed lyrics, playback clock, visibility, preferences, and
optional spectrum data from the Rust music panel. It does not own provider
sessions, the queue, or audio playback.

## Scene sources

The 15 configured modes are `mineradio`, `classic`, `cadenza`, `partita`, `fume`,
`tilt`, `monet`, `sonnet`, `cappella`, `diorama`, `pendolo`, `tempera`,
`nebbia`, `hanabi`, and `machi`. Mineradio uses the standalone local Three.js
stage. The other 14 modes load Folia ESM in a same-origin iframe. Their local
bundles include React and ReactDOM 19.3.0 and the per-mode renderer dependencies.
No remote module is loaded. The broader Electron and online-provider shells do
not start with this runtime.

The 32-bin Folia analysis input is formed from GlassBoard's 24 log-spaced
display bands: `eq24` retains the 24 measured levels, `bins` linearly
interpolates 32 normalized values, and `energy` is their mean. `eq24` is
visualization data; the analyzer does not alter PCM playback. `SOURCES.md`, the
asset manifests, upstream snapshots, and corresponding license files document
the renderer and package provenance. Three.js is version 0.128.0 in the
Mineradio renderer. esbuild 0.25.12 is a build-time asset tool only.

## Capture and shutdown

On Windows, starting the optional visual runtime also starts a WASAPI
`eRender/eConsole` loopback worker. The worker captures the default render
endpoint, analyzes 1024-sample windows into 24 bands, and publishes immutable
JSON snapshots. Endpoint format or device failures remain in the runtime
evidence while bounded reconnect attempts run.

`Runtime::shutdown` cancels and joins the audio worker, waits for the sourced
renderer disposal report, closes the browser's owned Windows Job, then stops
the local asset server. Before removing a Folia iframe, the host sends a dispose
message; the iframe dispatches the upstream `pagehide` handler, waits for React
unmount and scene cleanup to return, then acknowledges disposal to the host.
`visual-shutdown.json` records renderer disposal, Folia acknowledgment, audio
status/packet count/join, and browser natural-exit/Job evidence. The external
visual probe requires renderer disposal, a Folia acknowledgment except for the
standalone Mineradio stage, audio worker join, natural browser exit with code 0,
and zero active Job processes before it passes.

The host owns game-mode visibility. It may publish `visible: false` or close the
runtime when the global window policy suppresses surfaces.
