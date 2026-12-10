# HarborDesk Pomodoro widget

Standalone native Win32 focus timer implemented as the
`harbor-pomodoro-widget` library. It is a member of HarborDesk's root Cargo
workspace and uses the root workspace lockfile.

## Public entry points

```rust
harbor_pomodoro_widget::run()?;
harbor_pomodoro_widget::self_check()?;
```

The Dock host CLI contract is:

| Arguments | Host action | Result |
| --- | --- | --- |
| `HarborDock.exe --pomodoro` | Call `harbor_pomodoro_widget::run()` | Show the timer; exit 0 when it closes, nonzero on launch/runtime error |
| `HarborDock.exe --pomodoro-check` | Call `harbor_pomodoro_widget::self_check()` | No user profile access or instance lock; print `PASS pomodoro rules and hidden native controls` and exit 0, or print `FAIL: <error>` to stderr and exit nonzero |

The crate has no executable of its own. The native window class is
`HarborDesk.Pomodoro.v1`; it uses standard Win32 STATIC, EDIT, BUTTON, and
checkbox controls with dialog keyboard navigation. The shared
`Kind::Pomodoro` layout entry is available to the host integration.

## Control IDs

| ID | Control |
| ---: | --- |
| 4201 | Phase |
| 4202 | Round / configured round count |
| 4203 | Completed focus sessions |
| 4204 | Remaining time (`Heading` font) |
| 4205 | Focus duration, minutes |
| 4206 | Short break, minutes |
| 4207 | Long break, minutes |
| 4208 | Focus rounds, 2–8 |
| 4209 | Automatically start next phase |
| 4210 | Start / pause / resume |
| 4211 | Skip current phase |
| 4212 | Reset current phase |
| 4213 | Reset all progress |
| 4214 | In-window status and completion notice |
| 4215–4218 | Settings labels |
| 4219 | Keyboard usage hint |

## Data contract

Settings and timer state are independent of WidgetLayout and live at
`%LOCALAPPDATA%/HarborDesk/Pomodoro/pomodoro-v1.json`. Missing data is not
eagerly created. Schema version 1 is:

```json
{
  "version": 1,
  "settings": {
    "focus_minutes": 25,
    "short_break_minutes": 5,
    "long_break_minutes": 15,
    "rounds": 4,
    "auto_start": true
  },
  "session": {
    "phase": "focus",
    "round": 1,
    "completed_focus": 0,
    "status": "idle",
    "remaining_ms": 1500000,
    "due_unix_ms": null
  }
}
```

`due_unix_ms` is an integer UTC deadline only while `status` is `running`;
otherwise it is `null`. `remaining_ms` is retained in every state. Unknown
fields, malformed records, invalid settings, and unsupported versions are
rejected and left unchanged. Writes use a same-directory flushed temporary
file and atomic replace. The profile-local owner lock is
`pomodoro.instance.lock` and the shared layout preference is `Kind::Pomodoro`.

The countdown itself uses monotonic time. Restart/resume compares the stored
UTC deadline against the UTC sample, caps elapsed time to the recorded
remaining duration, and settles at most one expired phase. A backwards wall
clock adjustment therefore cannot extend an existing saved session.
