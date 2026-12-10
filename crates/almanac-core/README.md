# HarborDesk offline almanac data

`harbor-almanac-core` embeds `data/almanac.bin`, an immutable 737,995-byte
little-endian table covering every Gregorian date from 1900-01-01 through
2100-12-31 (73,414 days). The runtime uses no network, clock, JavaScript
engine, filesystem access, or external Rust dependency. `lookup(Date)` returns
`None` for invalid and out-of-range dates.

## Public API

```rust
use harbor_almanac_core::{lookup, Date};

let today = Date::new(2026, 2, 17).unwrap();
let day = lookup(today).unwrap();
assert_eq!(day.lunar_date, "正月初一");
```

`Day` contains the display label, lunar date, ordered festivals, optional solar
term, optional source-published holiday (`name` and `work` flag), ganzhi year,
month and day, Sunday-based weekday, ordered `yi` and `ji`, and the four source
directions (`wealth`, `joy`, `fortune`, `yang_noble`). Missing holiday schedules
remain `None`; future statutory dates are never inferred.

## Source and license

The immutable input is the local Lume `native-rebuild` snapshot:

- `core/almanac/almanac_data.inc` and its `almanac_data.sources.json`;
- `core/almanac/almanac_directions.inc` and its source manifest;
- `core/calendar/lunar_data.inc` and its `lunar_data.sources.json`.

Those generated tables derive from `lunar-javascript` 1.7.7, Copyright (c) 2018
6tail, under MIT. The exact upstream hashes and generated-table provenance are
recorded in `data/manifest.json`; the upstream MIT notice is included as
`data/LUNAR-JAVASCRIPT-LICENSE.txt`. The Rust crate itself follows the
workspace's AGPL-3.0-only license. Source snapshots are read-only inputs.

## Deterministic regeneration and full comparison

From the HarborDesk workspace root, pass the Lume checkout's `native-rebuild`
directory. Both commands operate offline and write only within this crate:

```powershell
python crates/almanac-core/tools/generate.py `
  --source-root 'F:/path/to/Lumedesktop-main/native-rebuild'

python crates/almanac-core/tools/compare_all.py `
  --source-root 'F:/path/to/Lumedesktop-main/native-rebuild'

cargo test --offline --manifest-path crates/almanac-core/Cargo.toml
```

The generator checks the three source-table SHA-256 values against their
checked-in provenance manifests before conversion. The comparison tool invokes
the Rust public API for every day and independently decodes the original native
tables with Python; it checks all 13 exposed field groups and writes the exact
verification record to `data/verification.json`. The table has no timestamps or
machine-specific paths, so a rerun from the same source snapshot is byte-stable.

## Verified snapshot

- Source range: 1900-01-01..2100-12-31, 73,414 dates.
- Full API comparison: 73,414 dates, 954,382 field-group comparisons, zero
  differences.
- Packed table: 737,995 bytes; SHA-256
  `f5bc07cf02990a11ff15bdd711109cf64b9a8c5b3724a3b8613adbca108996ef`.
- Canonical Rust JSONL export: 33,342,587 bytes; SHA-256
  `4373c78c11d23391c188b16c1a394f78bf13fdc2d90f7cca8ce46db197e098e2`.

See `data/manifest.json` and `data/verification.json` for provenance, counts,
input digests, and the reproducible comparison result.
