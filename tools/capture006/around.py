#!/usr/bin/env python3
"""What the vendor reads right before and right after each actuator command (capture 006 operations).
For every tray/X trigger, pump on/off and 410B=DE write, prints the non-idle register reads (value) issued
in the 0.6 s before it (and after the previous actuator), and the first non-idle reads after the move
completed (0x400F bit 0).  Idle-loop reads (4008, 400D, 4108, 417C-F, 4A04-7, 40A0, 40B3, 410F) are hidden;
0x400F is summarised as its value sequence.   python3 around.py [operation ...]"""
import sys, os
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from cleans import extract, OPERATIONS
from ops import clk

IDLE = ({0x4008, 0x400d, 0x4108, 0x40a0, 0x40b3, 0x410f, 0x4a0d, 0x4004} | set(range(0x417c, 0x4180)) | set(range(0x4a04, 0x4a08))
        | set(range(0x41c0, 0x41c4)) | set(range(0x40d0, 0x40d7)) | set(range(0x5000, 0x6000)))  # + head-board port, flash

def acts(e):
    out = []
    for m in e['motors']:
        kind = ('TRAY ' + ('UP' if m['c0'] == 0x3a else 'DOWN')) if m['cmd'] & 0x80 else ('X ' + ('AWAY' if m['cmd'] == 0x43 else 'HOME'))
        out.append((m['t'], f"{kind} len={m['len']}", m['t'] + (m['done'] or 0)))
    for a, b in e['pumps']:
        out.append((a, 'PUMP ON', a))
        if b: out.append((b, 'PUMP OFF', b))
    for a, b in e['de']:
        out.append((a, '410B=DE', a)); out.append((b, '410B leave DE', b))
    return sorted(out)

def run(name):
    e = extract(name); ops = e['ops']; A = acts(e)
    print(f'== {name}')
    prev_end = e['lo']
    for i, (t, what, done) in enumerate(A):
        lo = max(prev_end, t - 0.6)
        before = [f'{a:04x}={v:02x}' for tt, k, a, v in ops if k == 'R' and lo <= tt < t and a not in IDLE and a != 0x400f]
        nxt = A[i + 1][0] if i + 1 < len(A) else e['hi']
        after = [f'{a:04x}={v:02x}' for tt, k, a, v in ops if k == 'R' and done <= tt < min(nxt, done + 0.6)
                 and a not in IDLE and a != 0x400f]
        f = []
        for tt, k, a, v in ops:
            if k == 'R' and a == 0x400f and t <= tt <= done + 0.01 and (not f or f[-1] != v): f.append(v)
        print(f"  {clk(t)} {what:22s} before: {' '.join(before) or '-':40s} 400f: {'/'.join('%02x' % x for x in f) or '-':12s} after: {' '.join(after) or '-'}")
        prev_end = max(prev_end, done)

if __name__ == '__main__':
    for n in (sys.argv[1:] or [o[0] for o in OPERATIONS]): run(n)
