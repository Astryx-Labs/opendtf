#!/usr/bin/env python3
"""Last 0x400F / 0x40A0 / 0x410E values read before every X-move trigger and every arm, over all jobs."""
import collections
from ops import window, clk
from passes import WIN
cm = collections.Counter(); ca = collections.Counter(); cf = collections.Counter()
for k, (lo, hi) in WIN.items():
    last = {}; prev400b = []
    for t, kk, a, v in window(lo, hi):
        if kk == 'R': last[a] = v
        if kk == 'W' and a == 0x400b:
            if v in (0x42, 0x40, 0xc0) and prev400b[-2:] in ([0x46, 0x43], [0x44, 0x41], [0xc4, 0xc1]):
                cm[(k == 'strip', {0x42: 'away', 0x40: 'home', 0xc0: 'seek'}[v], hex(last.get(0x400f, -1)))] += 1
            prev400b.append(v)
        if kk == 'W' and a == 0x410b and v & 1:
            ca[('400f', hex(last.get(0x400f, -1)), '40a0', hex(last.get(0x40a0, -1)), '40a2', hex(last.get(0x40a2, -1)))] += 1
        if kk == 'W' and a == 0x40a4 and v == 1:
            cf[('410e', hex(last.get(0x410e, -1)), '40a0', hex(last.get(0x40a0, -1)))] += 1
print('move triggers (strip?, kind, last 400F):'); [print(' ', n, x) for x, n in cm.most_common()]
print('arms:'); [print(' ', n, x) for x, n in ca.most_common()]
print('feeds:'); [print(' ', n, x) for x, n in cf.most_common()]
