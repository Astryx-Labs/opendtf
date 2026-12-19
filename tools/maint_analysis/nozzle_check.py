#!/usr/bin/env python3
"""Decode the nozzle-check pass buffer (capture 005, 13:35:26.8-13:35:27.0, EP 0x01) with
raster_model.decode_bits/_place and describe the pattern.  python3 nozzle_check.py [--dump]"""
import sys, os, struct
from collections import defaultdict, Counter
HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.join(HERE, '..', 'pass_analysis')); sys.path.insert(0, os.path.join(HERE, '..'))
from ops import PCAP, T, clk
import raster_model as rm

ROWN = ['K', 'C', 'M', 'Wa', 'Y', 'Wb']

def capture_buffer(lo='13:35:26.5', hi='13:35:27.5', pcap=PCAP):
    d = open(pcap, 'rb').read(); off = 24; buf = b''; lo, hi = T(lo), T(hi)
    while off + 16 <= len(d):
        sec, usec, incl, orig = struct.unpack('<IIII', d[off:off + 16]); p = d[off + 16:off + 16 + incl]; off += 16 + incl
        if len(p) < 27: continue
        hl = struct.unpack('<H', p[0:2])[0]
        if struct.unpack('<H', p[19:21])[0] != 4 or p[21] != 1 or p[16] & 1: continue
        t = sec + usec / 1e6
        if lo <= t <= hi and struct.unpack('<I', p[23:27])[0]:
            assert incl == orig, 'truncated URB'
            buf += bytes(p[hl:])
    return buf

def runs(xs):
    xs = sorted(xs); out = []; s = p = xs[0]
    for x in xs[1:]:
        if x != p + 1: out.append((s, p)); s = x
        p = x
    out.append((s, p)); return out

def main():
    buf = capture_buffer()
    W = len(buf) // 720
    print(f'buffer {len(buf)} bytes = {W} columns x 720 (remainder {len(buf) % 720})')
    bits = list(rm.decode_bits(buf))
    print('set bits:', len(bits))
    # pass geometry from the arm registers: AWAY (n even), 0x4130 = 2976 -> X0 = 0
    X0 = 0; n = 0
    by = defaultdict(set); cols = defaultdict(set); planes = Counter()
    for col, r, qq in bits:
        by[(r, qq % 180)].add(col); planes[(r, qq // 180)] += 1
    for r in range(6):
        qs = sorted(q for (rr, q) in by if rr == r)
        if not qs: print(f'row {ROWN[r]:2s}: no bits'); continue
        allc = set().union(*(by[(r, q)] for q in qs))
        print(f'row {ROWN[r]:2s}: nozzles {len(qs)} ({qs[0]}..{qs[-1]}), planes {planes[(r,0)]}/{planes[(r,1)]} (small-bit/large-bit), '
              f'cols {min(allc)}..{max(allc)}, image x {min(allc)-rm.OFF[r]}..{max(allc)-rm.OFF[r]}')
    # per row: the column runs of each nozzle
    print('\nper-nozzle column runs (image x = col - OFF[r]); grouped by identical run sets:')
    for r in range(6):
        groups = defaultdict(list)
        for (rr, q), cs in sorted(by.items()):
            if rr != r: continue
            key = tuple((a - rm.OFF[r], b - rm.OFF[r]) for a, b in runs(cs))
            groups[key].append(q)
        for key, qs in sorted(groups.items(), key=lambda kv: kv[1][0]):
            qr = runs(qs)
            qtxt = ','.join(f'{a}-{b}' if a != b else f'{a}' for a, b in qr)
            ktxt = ' '.join(f'[{a},{b}]' for a, b in key[:8]) + (' ...' if len(key) > 8 else '')
            print(f'  {ROWN[r]:2s} q={qtxt:30s} {len(key):3d} runs: {ktxt}')
    if '--dump' in sys.argv:
        for (r, q), cs in sorted(by.items()):
            print(ROWN[r], q, runs(cs))

if __name__ == '__main__':
    main()

def glyph(r, q0=66, q1=118, buf=None):
    """ASCII render of the label block (first 57 columns) of head row r: '#' = fires, '.' = gap."""
    buf = buf or capture_buffer()
    by = defaultdict(set)
    for col, rr, qq in rm.decode_bits(buf):
        if rr == r and qq < 180: by[qq].add(col - rm.OFF[r])
    s = min(min(v) for v in by.values())
    for q in range(q0, q1):
        print(f'{q:3d} ' + ''.join('#' if s + i in by[q] else '.' for i in range(57)))

if __name__ == '__main__' and '--glyph' in sys.argv:
    b = capture_buffer()
    for r in range(6):
        print(ROWN[r]); glyph(r, buf=b)
