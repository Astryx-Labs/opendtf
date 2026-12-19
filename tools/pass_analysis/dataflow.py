#!/usr/bin/env python3
"""When is each EP01 pass buffer sent relative to the pass sequence?
For buffer i: number of arms issued and passes completed (0x410E read == 0x05 after an arm) before it,
plus the 0x4040/0x4044/0x4144 counters."""
from ops import window, clk
from passes import WIN
for k, (lo, hi) in WIN.items():
    arms = done = 0; waiting = False; rows = []; cur = 0
    for t, kk, a, v in window(lo, hi):
        if kk == 'W' and a == 0x410b and v & 1: arms += 1; waiting = True
        if kk == 'R' and a == 0x410e and v == 0x05 and waiting: done += 1; waiting = False
        if kk == 'D':
            cur += 1 if True else 0
            if a != 2097152: rows.append((arms, done))
    lead = [i - d for i, (a_, d) in enumerate(rows)]
    print(f'{k:6s} buffers={len(rows)} (arms,done) before buffer i: {rows[:8]}{"..." if len(rows) > 8 else ""}  i-done: {sorted(set(lead))}')
