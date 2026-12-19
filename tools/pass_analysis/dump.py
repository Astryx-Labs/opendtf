#!/usr/bin/env python3
"""Dump a compressed register timeline: python3 dump.py HH:MM:SS.s HH:MM:SS.s [--noidle]
Consecutive identical lines are collapsed with a repeat count. Reads show addr=value.
Position (0x417C-F) reads are combined into POS=<signed>."""
import sys, struct
from ops import window, clk

IDLE = {0x4108, 0x417c, 0x417d, 0x417e, 0x417f, 0x4008, 0x400d, 0x400f, 0x40a0, 0x40b3, 0x410f}

def lines(ops, noidle=False):
    pos = {}
    for t, k, a, v in ops:
        if k == 'Q': continue
        if k == 'D':
            yield t, f'DATA {a} bytes ({a//720} cols)' if a % 720 == 0 else f'DATA {a} bytes'
            continue
        if k == 'R' and 0x417c <= a <= 0x417f:
            pos[a] = v
            if a == 0x417f:
                yield t, 'POS=%d' % struct.unpack('<i', bytes(pos.get(x, 0) for x in range(0x417c, 0x4180)))[0]
            continue
        if noidle and a in IDLE and not (k == 'W' and a == 0x4108 and v not in (0, 8)):
            continue
        yield t, f'{k} {a:04x}={v:02x}'

def compress(ls):
    out = []; prev = None; cnt = 0; t0 = None
    # group lines into "blocks" of identical consecutive single lines
    for t, s in ls:
        if s == prev: cnt += 1; continue
        if prev is not None: out.append((t0, prev, cnt))
        prev, cnt, t0 = s, 1, t
    if prev is not None: out.append((t0, prev, cnt))
    return out

if __name__ == '__main__':
    noidle = '--noidle' in sys.argv
    a = [x for x in sys.argv[1:] if not x.startswith('--')]
    for t, s, c in compress(lines(window(a[0], a[1]), noidle)):
        print(clk(t), s, f'x{c}' if c > 1 else '')
