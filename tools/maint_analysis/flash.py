#!/usr/bin/env python3
"""Persistent-storage bookkeeping (0x40D0-0x40D6 command block + 0x5000 window).
Lists every 0x40D0 command with its parameter bytes, how long 0x40D6 stayed busy, and the
0x5000+ reads/writes issued since the previous command.  python3 flash.py START END
DO NOT REPLICATE: command 0x1D is very likely an erase/program of on-board flash."""
import sys, os
sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), '..', 'pass_analysis'))
from ops import window, clk

def run(lo, hi):
    p = {}; r5 = w5 = 0; lo5 = hi5 = None; busy = []; cur = None; rows = []
    def flush():
        if cur: rows.append((*cur, r5, w5, lo5, hi5, busy[:]))
    for t, k, a, v in window(lo, hi):
        if k == 'W' and 0x40d1 <= a <= 0x40d5: p[a] = v
        elif k == 'W' and a == 0x40d0:
            flush(); cur = (t, v, dict(p)); r5 = w5 = 0; lo5 = hi5 = None; busy = []
        elif a >= 0x5000 and k in 'RW':
            if k == 'R': r5 += 1
            else: w5 += 1
            lo5 = a if lo5 is None else min(lo5, a); hi5 = a if hi5 is None else max(hi5, a)
        elif k == 'R' and a == 0x40d6 and cur:
            if not busy or busy[-1][1] != v: busy.append((t - cur[0], v))
    flush()
    for t, cmd, p, r5, w5, lo5, hi5, b in rows:
        par = ' '.join('%02x' % p.get(a, 0) for a in range(0x40d1, 0x40d6))
        bs = ' '.join('%+.3fs:%02x' % x for x in b)
        win = f'{lo5:#06x}-{hi5:#06x}' if lo5 is not None else '-'
        print(f'{clk(t)} 40d0={cmd:02x} [40d1..5={par}]  then 5xxx R={r5} W={w5} {win}  40d6: {bs}')

if __name__ == '__main__':
    run(sys.argv[1], sys.argv[2])
