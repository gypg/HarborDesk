# Developer tools: sources and closed inputs

The developer tools below are kept separate from the product build. Their
HarborDesk-side source is the `HarborDock 0.6.0-preview.3 source snapshot`.
The Lume source revision recorded in this tree is 1.1.6,
`a38f30bf86b495d70ab45ba488acd088090ac44e`.

## Tool and input closure

| Entry point | Required local inputs / support | External runtime |
|---|---|---|
| `p1_assets.py` | `desktop/lume/native-rebuild/packaging/lume.ico`, `src/native/studio/art/edge.bgra`, `desktop/lume/native-rebuild/ui/assets/icons/lume-rounded-v1/music-default-256.png` | Python + Pillow; `--verify-only` checks the embedded BGRA outputs without writing |
| `generate_studio_art.py` | No external image inputs; fixed procedural seed `0x051C0A7E` | Python 3.11.9 + Pillow 12.3.0 is the generator's recorded reference environment (`requirements.txt`) |
| `p1_backdrop.py` | No external image inputs; fixed seed `99337` | Python + Pillow |
| `p1_shader_check.py` | `desktop/lume/native-rebuild/tests/unit/material_shader_test.cpp`, `material_studio_shader_test.cpp`, the Lume headers listed below, and the existing `handoff/evidence/p0/material-shader-bytecode.h` | Windows, Visual Studio C++ Build Tools (`cl.exe`/`vswhere`), Windows SDK, D3D11 WARP; the tests render synthetic inputs and do not use a desktop window |
| `p2_actions_smoke.py` | `p1_window_smoke.py` and `p2_frame_probe.py`; it compiles a local Rust argument-recorder fixture instead of launching a browser | Windows, Rust compiler, HarborDesk test executable; the app is launched on a separately created test desktop |
| `p2_frame_probe.py` | `p1_window_smoke.py`; output CSV path must be new | Windows, HarborDesk test executable; replayed pointer messages run on the separately created test desktop |

The selected Lume C++ test closure added for `p1_shader_check.py` is:

* `desktop/lume/native-rebuild/tests/unit/material_shader_test.cpp`
* `desktop/lume/native-rebuild/tests/unit/material_studio_shader_test.cpp`
* `desktop/lume/native-rebuild/core/dynamic_island/island_shape.h`
* `desktop/lume/native-rebuild/platform/windows/material/material_api.h`

The other directly included material headers already present in
`desktop/lume/native-rebuild/platform/windows/material/` complete the local
include graph. `material-shader-bytecode.h` is an existing HarborDesk evidence
input, not copied or changed by this tool-set update.

`HarborDock.exe --tray-frames <new-directory>` records 12 native-control BMPs on an inactive desktop. `python tools/p2_tray_visual.py <bitmap-directory> <new-png-directory>` verifies their list text and filter changes and exports PNGs. This requires Pillow and NumPy.

## Provenance and licenses

The four existing entry points `p1_shader_check.py`, `p1_assets.py`,
`p2_actions_smoke.py`, and `p2_frame_probe.py`, together with
`p1_backdrop.py` and `generate_studio_art.py`, were byte-compared with the
corresponding extracted 03 source files before this closure update. The added
`p1_window_smoke.py` is copied from that same HarborDesk source tree. The four
new Lume C++ files above match the SHA-256 records in the 03 package's
`SNAPSHOT.jsonl`:

| File | SHA-256 |
|---|---|
| `tests/unit/material_shader_test.cpp` | `fd7c850fdc336a3736ef0acfd5706209da3b3c96dffd6986b65100fd5d454b57` |
| `tests/unit/material_studio_shader_test.cpp` | `638dbe34f6d5d2defc9e7abc56bcbb52dfd5ee33308f2cb345613084ba8224aa` |
| `core/dynamic_island/island_shape.h` | `039e7d2493f9a50e9d203dfff3f9243c038cec24bdafc6da3c45188b63545b75` |
| `platform/windows/material/material_api.h` | `959a4e2ecaed3b1ffb42c82def94bac3ea85275abe7a4fd39f55ccd7377f85de` |

The Lume source and its tests remain under the AGPL-3.0 notice in
`desktop/lume/LICENSE`; material-derived code also retains the upstream notice
and MIT license in `desktop/lume/native-rebuild/platform/windows/material/LumeGlass.NOTICE`.
The Lume icon input retains its source record at
`desktop/lume/native-rebuild/ui/assets/icons/lume-rounded-v1/SOURCES.md`.
Pillow is an external Python dependency (HPND license); it is pinned rather
than vendored. No unrelated Lume modules or old development-tree tools are
part of this closure.

## Offline reproduction

From the repository root, install the pinned Python dependency once, then run
the tools without network access:

```powershell
python -m pip install -r tools/requirements.txt
python -X utf8 -B tools/p1_assets.py --verify-only
python -X utf8 -B tools/generate_studio_art.py `
  --out ..\qa-preview3\generated-studio-art `
  --preview ..\qa-preview3\generated-studio-art.png
python -X utf8 -B tools/generate_studio_art.py `
  --out ..\qa-preview3\generated-studio-art --verify-only
python -X utf8 -B tools/p1_shader_check.py ..\qa-preview3\shader-check
```

The two `p2_*.py` runtime probes additionally require a built HarborDesk test
executable and Windows; their harnesses create a named test desktop and do not
attach to the interactive desktop. Keep all generated files under the
separate QA output directory, not in the product source tree.
