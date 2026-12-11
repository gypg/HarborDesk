# HarborDesk task recurrence model

This standalone crate computes deterministic task occurrence projections. It
has no storage, UI, clock, operating-system, or third-party crate dependency;
it does not read or write the existing Todo v1 document.

## Contract

- `CivilDate` accepts only the exact ASCII `YYYY-MM-DD` Gregorian form, years
  `0001` through `9999`, and valid month/day combinations.
- `Recurrence::new` validates a stable series key (1–128 ASCII letters,
  digits, `_` or `-`), inclusive start/end bounds, frequency parameters, and
  exception dates. Exceptions are skipped dates and cannot extend or mutate a
  series.
- Frequencies are interval-based daily, Monday–Friday, weekly on an explicit
  non-empty set of weekdays, and monthly. Weekly intervals count Monday-based
  weeks from the week containing the series start. Monthly `DayOfMonth(n)` is
  anchored to the supplied day and clamps to the month's last day (e.g. day 31
  becomes Feb 28/29 and returns to 31 in March); `LastDay` always means the
  actual final calendar day. Thus leap days and short months are deterministic.
- `occurrences_between` uses an inclusive query range and returns dates in
  ascending order. It rejects reversed ranges and more than 3,660 inclusive
  calendar days. A finite series end is inclusive.
- An occurrence's projection identity is the pair `(series_id, date)`; its
  canonical string is `series_id/YYYY-MM-DD`. Identity does not depend on
  query range, list position, exception filtering, or mutable task content.
- All APIs are pure calculations. Calling a projection never writes a task,
  advances a schedule, or consumes an exception.

## Offline verification

```powershell
pwsh -NoProfile -File crates/task-recurrence/tools/test-isolated.ps1
```

The script copies only this independent crate to a temporary directory and
runs its tests using Cargo offline mode. The repository root manifest/lockfile,
Todo v1 storage, and UI are not inputs to the crate.
