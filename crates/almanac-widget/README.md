# HarborDesk Almanac widget

Native Win32 offline almanac window backed by `harbor-almanac-core`.

## Public interface

```rust
harbor_almanac_widget::run()?;
harbor_almanac_widget::run_date("2026-02-17")?;
harbor_almanac_widget::self_check()?;
```

The window class is `HarborDesk.Almanac.v1`; Dock integration is planned for
widget ID 159. `run()` owns the default Almanac instance. Each `run_date`
argument owns an independent date instance with its own instance lock, layout,
and position sidecars; reopening the same date activates that instance, while
different requested dates can remain open side by side. An explicit date launch
does not reuse or alter the default window's unsubmitted date-field text.
Invalid calendar dates and dates outside the bundled 1900-01-01 through
2100-12-31 range are explained in the corresponding date window without
suppressing the rest of the UI. Enter submits the date field; Tab moves between
the date field, navigation buttons, and the scrollable details editor.

## Automation control IDs

| ID | Native control |
| ---: | --- |
| 4901 | Window heading |
| 4902 | Gregorian date and weekday |
| 4903 | Lunar date |
| 4904 | Source almanac label |
| 4905 | Date input prompt |
| 4906 | Editable `YYYY-MM-DD` date field |
| 4907 | Show date (default/Enter button) |
| 4908 | Previous supported day |
| 4909 | Return to local today |
| 4910 | Next supported day |
| 4911 | Date validation/range status |
| 4912 | Solar term |
| 4913 | Source festival list |
| 4914 | Holiday/workday schedule |
| 4915 | Wealth/joy/fortune/yang-noble directions |
| 4916 | Scrollable source-detail heading |
| 4917 | Read-only multiline source details (宜/忌 and directions) |
| 4918 | Keyboard and supported-range hint |
| 4919 | Profile/configuration notice |

Constants are exported by `harbor_almanac_widget::control_ids`; the complete
ID set is `control_ids::ALL`.

## Profile data and temporary layout kind

The default profile root is `%LOCALAPPDATA%/HarborDesk/Almanac`. Explicit-date
instances use `DateInstances/<YYYY-MM-DD>` below that root; malformed or
unsupported input uses a deterministic digest directory, rather than placing
user-provided text in a path. Each instance stores its own
`position-v1.json` and `WidgetLayout/almanac-v1.json`. Position is updated
only after an unlocked completed move or when a user-selected scale causes the
window to be clamped to a new origin; toggling the position lock does not
rescale or reposition the window.
The shared layout API uses `Kind::Almanac` below each instance's
`WidgetLayout` subdirectory. Default and explicit-date instances therefore
keep independent Almanac preferences, separate from Calendar. Missing,
malformed, unknown-field, and future-version configuration is never replaced
by default data.

For an isolated source build while the root workspace integration is pending:

```powershell
cargo test --manifest-path crates/almanac-widget/Cargo.toml --offline --locked
```
