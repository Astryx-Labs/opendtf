#!/usr/bin/env python3
"""Capture-013 helpers: Colorbox "Power ink flushing" (no printing).

Reuses ../capture011/cap011.py (configure('013'), device 20) and ../capture012/bidi12.py (motor/pump event list).
events(lo, hi) -> [(t, 'X', dir, len, tab, div) | (t, 'TRAY', 'up'/'down', len) | (t, 'PUMP', s) | (t, 'MIC', s)]
panel()        -> [(t, line, text)] front-panel lines (vendor control request 0xEC, 'WL' frames), changes only
python3 -I maint13.py   -> the flush as an event list plus the panel text
"""
import sys, os, struct, mmap
HERE = os.path.dirname(os.path.abspath(__file__))
for p in (HERE, os.path.join(HERE, '..', 'capture012')):
    if p not in sys.path: sys.path.insert(0, p)
import bidi12 as B          # imports cap012, which configures cap011 for 012 ...
import cap011 as c
c.configure('013', dev=20)  # ... so point it at 013 afterwards
import sem  # noqa: E402,F401

FLUSH = ('12:30:20.5', '12:31:12.5')   # 0C01 command .. cap done


def events(lo=FLUSH[0], hi=FLUSH[1]):
    return B.tray_and_x(c.T(lo) if isinstance(lo, str) else lo, c.T(hi) if isinstance(hi, str) else hi)


def panel():
    f = open(c.PCAP, 'rb'); d = mmap.mmap(f.fileno(), 0, access=mmap.ACCESS_READ)
    off = 24; L = len(d); pend = None; out = []; last = {}
    while off + 16 <= L:
        sec, usec, incl, orig = struct.unpack_from('<IIII', d, off); s = off + 16; off = s + incl
        if incl < 28 or struct.unpack_from('<H', d, s + 19)[0] != c.DEV or d[s + 22] != 2: continue
        hl = struct.unpack_from('<H', d, s)[0]; t = sec + usec / 1e6; stage = d[s + 27]; data = bytes(d[s + hl:off])
        body = None
        if stage == 0 and len(data) >= 8 and data[1] == 0xEC and not data[0] & 0x80:
            if data[8:]: body = data[8:]
            else: pend = t
        elif stage == 1 and pend is not None and data:
            body = data; t = pend; pend = None
        if body and len(body) >= 25 and body[:2] == b'WL':
            ln = body[6]; txt = body[9:25].decode('latin-1').rstrip('\x00').strip()
            if last.get(ln) != txt: out.append((t, ln, txt)); last[ln] = txt
    return out


if __name__ == '__main__':
    for e in events(): print(c.clk(e[0]), *e[1:])
    for t, ln, txt in panel():
        if c.T(FLUSH[0]) <= t <= c.T(FLUSH[1]): print(c.clk(t), 'panel', ln, repr(txt))
