#!/usr/bin/env python3
"""Front-panel keys in capture 010: every press (a run of 0x400D reads != 0x60), the host's acknowledge
writes, the 21005 event, the panel text and the motion the host commanded. python3 keys.py"""
import struct
from cap010 import *

NAMES = {0x7E: 'RETURN', 0x71: 'ENTER', 0x75: 'DOWN', 0x76: 'UP', 0x79: 'LEFT', 0x72: 'RIGHT'}
MOTION = {0x400B, 0x40A4, 0x40C0}


def presses():
    """[(t_first, t_last, t_release, code, n_reads)] from the 400D poll."""
    out = []; cur = None
    for t, v in reads(0x400D):
        if v != 0x60:
            if cur and cur[3] == v: cur[1] = t; cur[4] += 1
            else:
                if cur: out.append(tuple(cur))
                cur = [t, t, None, v, 1]
        elif cur:
            cur[2] = t; out.append(tuple(cur)); cur = None
    if cur: out.append(tuple(cur))
    return out


def positions():
    """[(t, count)] from the latched 0x417C..F reads."""
    ops = all_ops(); out = []
    for i, (t, k, a, v) in enumerate(ops):
        if k == 'R' and a == 0x417C and i + 3 < len(ops) and ops[i + 3][2] == 0x417F:
            out.append((t, struct.unpack('<i', bytes([v, ops[i + 1][3], ops[i + 2][3], ops[i + 3][3]]))[0]))
    return out


def le(ws, base, n=4):
    d = {a: v for a, v in ws}
    return sum(d.get(base + i, 0) << (8 * i) for i in range(n))


def x_moves(lo=None, hi=None):
    """X/tray triggers: the 400B start sequence (…, R|4|2?, R|1, R) with the profile written just before.
    Returns [(t, kind, length, tab, div, direction_bits)] kind = 'X' (400B bit 7 clear) or 'TRAY'."""
    ops = all_ops(); out = []; prof = {}
    for i, (t, k, a, v) in enumerate(ops):
        if lo and t < lo or hi and t > hi: continue
        if k == 'W' and 0x4050 <= a <= 0x405F: prof[a] = v
        if k == 'W' and a == 0x400B and v & 1:
            out.append((t, 'TRAY' if v & 0x80 else 'X', le(prof.items(), 0x4054), le(prof.items(), 0x4050, 2),
                        le(prof.items(), 0x405C), v))
    return out


def x_stops(lo=None, hi=None):
    """The stop pattern (new in capture 010): W 400B = R, R|4, R, R|4 within 10 ms, bit 0 never set (no start),
    then W 400B = R again (immediately or ~0.13 s later). Returns the time of the first write."""
    ops = all_ops(); out = []
    w = [(t, v) for t, k, a, v in ops if k == 'W' and a == 0x400B and (lo is None or t >= lo) and (hi is None or t <= hi)]
    i = 0
    while i + 3 < len(w):
        a, b, c, d = w[i:i + 4]
        if not any(x[1] & 1 for x in (a, b, c, d)) and b[1] == a[1] | 4 == d[1] and c[1] == a[1] and d[0] - a[0] < 0.01:
            out.append(a[0]); i += 4
        else:
            i += 1
    return out


def feeds(lo=None, hi=None):
    """Y feed starts (40A4 04 -> 01 -> 00 with the 4080/4084/408C block) and stops (40A4 04 -> 00 with no 01)."""
    ops = all_ops(); out = []; blk = {}
    seq = [(t, a, v) for t, k, a, v in ops if k == 'W' and (0x4080 <= a <= 0x408F or a in (0x40A1, 0x40A4))
           and (lo is None or t >= lo) and (hi is None or t <= hi)]
    for j, (t, a, v) in enumerate(seq):
        if a != 0x40A4: blk[a] = v; continue
        if v == 0x01:
            out.append((t, 'START', blk.get(0x40A1), le(blk.items(), 0x4080, 2), le(blk.items(), 0x4084), le(blk.items(), 0x408C)))
        if v == 0x04 and j + 1 < len(seq) and seq[j + 1][1] == 0x40A4 and seq[j + 1][2] == 0x00:
            out.append((t, 'STOP', None, None, None, None))
    return out


if __name__ == '__main__':
    ev = events(); pos = positions()
    for p in presses():
        t0, t1, tr, code, n = p
        e = [f for f in ev if t0 - 0.05 <= f[0] <= (tr or t1) + 0.3 and f[1] != 4.0]
        print('%s  400D=%02x %-6s polls=%d held<=%.3fs  events=%s' % (
            clk(t0), code, NAMES.get(code, '?'), n, (tr or t1) - t0, ['%s %.1f' % (clk(a), b) for a, b, c in e]))
    print('\nX/tray starts:')
    for m in x_moves():
        pb = [c for t, c in pos if t <= m[0]]
        print('  %s %-4s len=%d tab=%d div=%d 400B=%02x pos_before=%s' % (clk(m[0]), m[1], m[2], m[3], m[4], m[5], pb[-1] if pb else None))
    print('stops:', [clk(t) for t in x_stops()])
    print('feeds:'); [print('  ', clk(f[0]), *f[1:]) for f in feeds()]
