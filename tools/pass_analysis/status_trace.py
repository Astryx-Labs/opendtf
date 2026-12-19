#!/usr/bin/env python3
"""Value-change trace of status registers + positions + motion triggers.
python3 status_trace.py START END"""
import struct, sys
from ops import window, clk
REGS = (0x400f, 0x400d, 0x4008, 0x410f, 0x40b3, 0x410e, 0x40a0, 0x40a2, 0x4a0c, 0x4a0e, 0x40d6)
def trace(lo, hi):
    pos = {}; cur = {}
    for t, k, a, v in window(lo, hi):
        if k == 'R' and 0x417c <= a <= 0x417f:
            pos[a] = v
            if a == 0x417f: yield t, 'POS=%d' % struct.unpack('<i', bytes(pos.get(x, 0) for x in range(0x417c, 0x4180)))[0]
        elif k == 'R' and a in REGS:
            if cur.get(a) != v: cur[a] = v; yield t, f'{a:04x}={v:02x}'
        elif k == 'W' and a == 0x400b and v in (0x42, 0x40, 0xc0): yield t, f'== MOVE trigger 400b={v:02x}'
        elif k == 'W' and a == 0x40a4 and v == 1: yield t, '== YFEED trigger'
        elif k == 'W' and a == 0x410b and v & 1: yield t, f'== ARM 410b={v:02x}'
        elif k == 'D': yield t, f'== DATA {a}'
if __name__ == '__main__':
    prev = None
    for t, s in trace(sys.argv[1], sys.argv[2]):
        if s == prev: continue
        prev = s; print(clk(t), s)
