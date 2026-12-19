#!/usr/bin/env python3
"""Per-pass register table for capture-008 jobs A and B.

passes(job) -> list of dicts {t, dir ('AWAY'/'HOME'), fire (0x4130), W (0x4134), move, feed, ytab, ydiv,
                              r4138, consts (set of 4120/4150 values seen)}
One entry per arm (410b = DIR|1 pulse). Feeds are attached to the pass they follow.
"""
import sys, os, re
sys.path.insert(0, os.path.join(os.path.dirname(__file__), '..', 'pass_analysis'))
import sem
from cap008 import ops_window, WIN, T, clk


def passes(job, pad=1.5):
    lo, hi = T(WIN[job][0]) - pad, T(WIN[job][1]) + pad
    out = []; pend = {}; consts = set(); moves = []
    for t, s in sem.events(ops_window(lo, hi)):
        m = re.match(r'W (R4130|R4134) = (\d+)', s)
        if m:
            pend[m.group(1)] = int(m.group(2)); continue
        if s.startswith('W 410b='):
            v = int(s[7:], 16)
            if v in (0x11, 0x01):
                out.append(dict(t=t, dir='AWAY' if v & 0x10 else 'HOME', fire=pend.get('R4130'), W=pend.get('R4134'),
                                move=None, feed=None, r4138=None, pos=[], r4144=None))
            continue
        m = re.match(r'XMOVE (\S+) len=(\d+) tab=(\d+) div=(\d+)', s)
        if m:
            moves.append((t, m.group(1), int(m.group(2)), int(m.group(3)), int(m.group(4))))
            if out and out[-1]['move'] is None and m.group(3) == '1600' and m.group(4) == '16058228':
                out[-1]['move'] = (m.group(1), int(m.group(2)))
            continue
        m = re.match(r'YFEED len=(\d+) tab=(\d+) div=(\d+)', s)
        if m and out and out[-1]['feed'] is None:
            out[-1]['feed'] = int(m.group(1)); out[-1]['ytab'] = int(m.group(2)); out[-1]['ydiv'] = int(m.group(3))
            continue
        m = re.match(r'R POS = (-?\d+)', s)
        if m and out and out[-1]['move'] is None:
            out[-1]['pos'].append(int(m.group(1))); continue
        m = re.match(r'R R4144 = (-?\d+)', s)
        if m and out and out[-1]['r4144'] is None and out[-1]['r4138'] is not None:
            out[-1]['r4144'] = int(m.group(1)); continue
        m = re.match(r'R R4138 = (-?\d+)', s)
        if m and out:
            out[-1]['r4138'] = int(m.group(1)); continue
        if s.startswith('W R412') or s.startswith('W 4150') or s.startswith('W R416'):
            consts.add(s)
    return out, moves, consts


if __name__ == '__main__':
    for j in sys.argv[1:] or 'AB':
        ps, moves, consts = passes(j)
        print(f'== job {j}: {len(ps)} arms; constants seen: {sorted(consts)}')
        for i, p in enumerate(ps):
            print(i, clk(p['t']), p['dir'], p['fire'], p['W'], p['move'], p['feed'], p.get('ytab'), p.get('ydiv'), p['r4138'])
        print('profiles:', sorted({(m[1], m[3], m[4]) for m in moves}))
