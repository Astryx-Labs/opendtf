#!/usr/bin/env python3
"""Semantic timeline: multi-byte registers merged, motion triggers recognised.
python3 sem.py START END [--all]   (times HH:MM:SS.s, capture 006)
Hides idle polling (0x4108 0/8 toggles, 0x4008/0x400D/0x400F/0x410F/0x40B3/0x4A04 reads),
0x41C0-2 head-board port and 0x5000+ table traffic unless --all."""
import sys, struct
from ops import window, clk

W32 = {0x4054: 'XLEN', 0x405c: 'XDIV', 0x4060: 'F0', 0x4064: 'F1', 0x4068: 'F2', 0x406c: 'F3',
       0x4084: 'YLEN', 0x408c: 'YDIV', 0x4130: 'R4130', 0x4134: 'R4134', 0x412c: 'R412C', 0x4128: 'R4128',
       0x4078: 'R4078'}
W16 = {0x4050: 'XTAB', 0x4080: 'YTAB', 0x4120: 'R4120', 0x4124: 'R4124', 0x4126: 'R4126', 0x4160: 'R4160'}
R32 = {0x417c: 'POS', 0x413c: 'R413C', 0x4138: 'R4138', 0x4144: 'R4144', 0x4040: 'R4040', 0x4044: 'R4044',
       0x4a04: 'R4A04', 0x4140: 'R4140', 0x4148: 'R4148'}
QUIET_R = {0x4008, 0x400d, 0x400f, 0x410f, 0x40b3, 0x4108, 0x4a0d}

def span(tab):
    m = {}
    for b, nm in tab.items():
        n = 4 if tab in (W32, R32) else 2
        for i in range(n): m[b + i] = (b, nm, i, n)
    return m
WS = {**span(W32), **span(W16)}
for i in range(12): WS[0x4150 + i] = (0x4150, 'R4150', i, 12)
RS = span(R32)

def events(ops, show_all=False):
    acc = {}; racc = {}
    xm = {}; last400b = []
    for t, k, a, v in ops:
        if k == 'Q': continue
        if k == 'D':
            yield t, f'DATA {a}' + (f' = {a//720} cols' if a % 720 == 0 else ''); continue
        if not show_all and (0x41c0 <= a <= 0x41c2 or a >= 0x5000): continue
        if k == 'W':
            if a in WS:
                b, nm, i, n = WS[a]
                acc.setdefault(b, {})[i] = v
                if len(acc[b]) == n:
                    val = sum(acc[b][j] << (8 * j) for j in range(n)); del acc[b]
                    xm[nm] = val
                    if nm in ('XLEN', 'XDIV', 'XTAB', 'YLEN', 'YDIV', 'YTAB', 'F1', 'F2', 'F3'): continue
                    if nm == 'F0': yield t, 'W 4060-406F (F0..F3) = %#x' % val; continue
                    if nm == 'R4150': yield t, 'W 4150..415B = ' + val.to_bytes(12, 'little').hex(); continue
                    yield t, f'W {nm} = {val} ({val:#x})'
                continue
            if a == 0x400b and v in (0x42, 0x40, 0xc0) and last400b[-2:] in ([0x46, 0x43], [0x44, 0x41], [0xc4, 0xc1]):
                d = {0x46: 'AWAY', 0x44: 'HOME-WARD', 0xc4: 'SEEK-HOME'}[last400b[-2]]
                yield t, f'XMOVE {d} len={xm.get("XLEN")} tab={xm.get("XTAB")} div={xm.get("XDIV")}'
                last400b = []; continue
            if a == 0x400b:
                last400b.append(v)
                if v in (0x46, 0x43, 0x44, 0x41, 0xc4, 0xc1): continue
            if a == 0x40a4 and v == 0x01:
                yield t, f'YFEED len={xm.get("YLEN")} tab={xm.get("YTAB")} div={xm.get("YDIV")}'; continue
            if a == 0x40a4: continue
            if a == 0x4108 and v in (0, 8) and not show_all: continue
            if a == 0x4008 and v == 0x11 and not show_all: continue
            yield t, f'W {a:04x}={v:02x}'
        else:
            if a in RS:
                b, nm, i, n = RS[a]
                racc.setdefault(b, {})[i] = v
                if i == n - 1:
                    val = struct.unpack('<i', bytes(racc[b].get(j, 0) for j in range(4)))[0]; racc[b] = {}
                    if nm == 'R4A04' and not show_all: continue
                    yield t, f'R {nm} = {val}'
                continue
            if a in QUIET_R and not show_all: continue
            yield t, f'R {a:04x}={v:02x}'

def compress(evs):
    prev = None; cnt = 0; t0 = None
    for t, s in evs:
        if s == prev: cnt += 1; continue
        if prev is not None: yield t0, prev, cnt
        prev, cnt, t0 = s, 1, t
    if prev is not None: yield t0, prev, cnt

if __name__ == '__main__':
    a = [x for x in sys.argv[1:] if not x.startswith('--')]
    for t, s, c in compress(events(window(a[0], a[1]), '--all' in sys.argv)):
        print(clk(t), s, f'  x{c}' if c > 1 else '')
