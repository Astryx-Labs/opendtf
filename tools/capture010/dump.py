#!/usr/bin/env python3
"""Ops + control transfers in a window, with the idle loop folded away.
python3 dump.py 08:49:04.3 08:49:06 [--all]
Idle-loop traffic hidden unless --all: R/W 4008 (=11), R 400D (=60), the 4108 latch, POS reads, 400F/40A0/40B3/410F/4A04/401E polls,
the 0xED read-back after each frame. Panel frames are shown as text."""
import sys
from cap010 import *
IDLE_R = {0x4008, 0x400F, 0x40A0, 0x40B3, 0x410F, 0x4108, 0x417C, 0x417D, 0x417E, 0x417F, 0x4A04, 0x4A05, 0x4A06, 0x4A07, 0x401E}

def rows(lo, hi, everything=False):
    lo = T(lo) if isinstance(lo, str) else lo; hi = T(hi) if isinstance(hi, str) else hi
    ev = []
    for c in ctl():
        if not lo <= c['t'] <= hi: continue
        if c['req'] == 0xED and not everything: continue
        if c['req'] == 0xEC and c['wIndex'] == 26 and c['data'][:2] == b'WL':
            ev.append((c['t'], 'PANEL line %d %r' % (c['data'][6], c['data'][9:25].decode('latin-1'))))
        else:
            ev.append((c['t'], 'CTL bm=%02x req=%02x wValue=%04x wIndex=%d len=%d %s' % (c['bm'], c['req'], c['wValue'], c['wIndex'], c['wLength'], c['data'].hex())))
    pend = {}
    for t, k, a, v in window(lo, hi):
        if not everything:
            if k == 'Q': continue
            if k == 'R' and (a in IDLE_R or (a == 0x400D and v == 0x60)): continue
            if k == 'W' and ((a == 0x4008 and v == 0x11) or a == 0x4108): continue
        ev.append((t, '%s %04x %s' % (k, a, '' if v is None else '%02x' % v)))
    return sorted(ev, key=lambda e: e[0])

if __name__ == '__main__':
    for t, s in rows(sys.argv[1], sys.argv[2], '--all' in sys.argv): print(clk(t), s)
