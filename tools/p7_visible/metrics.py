"""Measure only changes to the test-owned pixels, using DXGI's composition QPC clock."""

import math


def quant(values, p):
    return (
        round(sorted(values)[math.ceil(len(values) * p / 100) - 1], 3)
        if values
        else None
    )


def metrics(rows, hz, start, end, turns, idle):
    if hz <= 0 or not start < end <= idle:
        raise ValueError("invalid phase boundaries")
    clean, near_turn, changes = [], [], []
    merged = idle_changes = idle_coalesced = 0
    previous = None
    discontinuity = False
    for stamp, accumulated, changed in rows:
        if (
            (previous is not None and stamp <= previous)
            or accumulated < 0
            or changed not in (-1, 0, 1)
        ):
            raise ValueError("invalid duplication frame")
        previous = stamp
        if start <= stamp < end:
            discontinuity |= accumulated != 1
            if changed == 1:
                if changes:
                    delta = (stamp - changes[-1]) * 1000 / hz
                    if discontinuity:
                        merged += 1
                    else:
                        clean.append(delta)
                        if any(stamp - hz * 0.05 <= t <= stamp for t in turns):
                            near_turn.append(delta)
                changes.append(stamp)
                discontinuity = False
        if stamp >= idle:
            idle_changes += changed == 1
            idle_coalesced += accumulated != 1
    if len(clean) < 30:
        raise ValueError(
            f"not enough independently observed moving images ({len(clean)} intervals)"
        )
    return {
        "changes": len(changes),
        "clean_intervals": len(clean),
        "coalesced_intervals": merged,
        "observed_changes_per_second": round(
            hz * (len(changes) - 1) / (changes[-1] - changes[0]), 2
        ),
        "p50_ms": quant(clean, 50),
        "p95_ms": quant(clean, 95),
        "max_ms": quant(clean, 100),
        "over25_ms": sum(v > 25 for v in clean),
        "near_turn_intervals": len(near_turn),
        "near_turn_p95_ms": quant(near_turn, 95),
        "idle_changes": idle_changes,
        "idle_coalesced": idle_coalesced,
    }


def return_metrics(rows, hz, leave, idle):
    """Time from the posted leave to the first/last changed strip; withhold if the baseline was moving."""
    before = [r for r in rows if leave - hz * 0.08 <= r[0] < leave]
    returning = [r for r in rows if leave <= r[0] < idle]
    changes = [s for s, _, ch in returning if ch == 1]
    stable = not any(ch == 1 for _, _, ch in before)
    clean = not any(acc != 1 for _, acc, _ in before + returning)
    reliable = stable and clean and bool(changes)
    return {
        "leave_changes": len(changes),
        "leave_clean": reliable,
        "leave_first_ms": (
            round((changes[0] - leave) * 1000 / hz, 3) if reliable else None
        ),
        "leave_last_ms": (
            round((changes[-1] - leave) * 1000 / hz, 3) if reliable else None
        ),
    }
