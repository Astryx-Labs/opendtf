#!/usr/bin/env python3
"""Capture-014 parser: hold-to-move via Colorbox's Move buttons (USBPcap, printer = USB address 29).

Thin wrapper around ../capture011/cap011.py (configure('014', 29)): register ops are parsed from
$OPENDTF_CAPTURES/014/usb-014-*.pcap and cached in $OPENDTF_CACHE (default $TMPDIR), never in the repo.
Nothing here talks to USB.

ops()          -> [(t, kind, addr, val)]   'W' write, 'Q' read request, 'R' read reply
tap()          -> [(t, dir, frame)]        21005 control-channel frames (Colorbox <-> vendor driver)
states()       -> [(t, f32)]               S2C 14 28 driver-state frames (4 Ready, 8 Move X, 9 Move Y, 10 ...)
rows(lo, hi)   -> folded dump (idle loop hidden)
"""
import os, sys, struct
sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), '..', 'capture011'))
import cap011 as _c

_c.configure('014', 29)
T, clk, window, tap = _c.T, _c.clk, _c.window, _c.tap
ops = _c.all_ops

IDLE_R = {0x4008, 0x400F, 0x40A0, 0x40B3, 0x410F, 0x4108, 0x417C, 0x417D, 0x417E, 0x417F,
          0x4A04, 0x4A05, 0x4A06, 0x4A07, 0x401E}


def states():
    return [(t, struct.unpack_from('<f', f, 5)[0]) for t, d, f in tap() if d == 'S2C' and f[:2] == b'\x14\x28']


def rows(lo, hi, everything=False):
    ev = []
    for t, k, a, v in window(lo, hi):
        if not everything:
            if k == 'Q': continue
            if k == 'R' and (a in IDLE_R or (a == 0x400D and v == 0x60)): continue
            if k == 'W' and ((a == 0x4008 and v == 0x11) or a == 0x4108): continue
        ev.append((t, '%s %04x %s' % (k, a, '' if v is None else '%02x' % v)))
    lo_t = T(lo) if isinstance(lo, str) else lo; hi_t = T(hi) if isinstance(hi, str) else hi
    for t, f in states():
        if lo_t <= t <= hi_t: ev.append((t, 'TAP 1428 %.1f' % f))
    return sorted(ev, key=lambda e: e[0])


if __name__ == '__main__':
    for t, s in rows(sys.argv[1], sys.argv[2], '--all' in sys.argv): print(clk(t), s)


def u32_reads(base, lo=None, hi=None):
    """[(t, value)] for every complete read of base..base+3 (little-endian, signed)."""
    out = []; cur = {}
    for t, k, a, v in ops():
        if k != 'R' or not base <= a <= base + 3: continue
        if lo is not None and t < lo: continue
        if hi is not None and t > hi: break
        if a == base: cur = {'t': t}
        cur[a - base] = v
        if a == base + 3 and len(cur) == 5:
            out.append((cur['t'], struct.unpack('<i', bytes(cur[i] for i in range(4)))[0]))
    return out


def reads(addr, lo=None, hi=None):
    return [(t, v) for t, k, a, v in ops() if k == 'R' and a == addr and (lo is None or t >= lo) and (hi is None or t <= hi)]
