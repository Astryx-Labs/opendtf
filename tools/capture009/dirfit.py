#!/usr/bin/env python3
"""Direction analysis: print-move and return-move lengths in the bidirectional (3) and unidirectional (4-6) bursts.

print move  STEPS = floor(K*|T - p|), T = far +- 850 (and the next pass's near +- 850 for bi, PASS_SPEC 4.1)
return move (uni only) STEPS = floor(K*(p - T)), T = 0x4130(next) - 850 (pre-roll point of the next AWAY pass)
For each move, report which POS read (index among the reads latched before the move) makes the formula exact.
"""
import sys, os, collections, math
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from passtab9 import passes, jobs
from cap009 import clk

K = 1.8829


def far(p):
    return p['fire'] + p['W'] if p['dir'] == 'AWAY' else p['fire'] - p['W']


def print_target(arms, k):
    p = arms[k]; nxt = arms[k + 1] if k + 1 < len(arms) else None
    if p['dir'] == 'AWAY':
        T = far(p) + 850
        if nxt is not None and nxt['dir'] == 'HOME': T = max(T, nxt['fire'] + 850)
    else:
        T = far(p) - 850
        if nxt is not None and nxt['dir'] == 'AWAY': T = min(T, nxt['fire'] - 850)
    return T


def fit(i):
    arms, moves, feeds = passes(i)
    pm = collections.Counter(); rm_ = collections.Counter(); rows = []
    for k, p in enumerate(arms):
        T = print_target(arms, k)
        hits = [j for j, x in enumerate(p['pos']) if math.floor(K * abs(T - x)) == p['move'][1]]
        pm[hits[0] if hits else None] += 1
        if p['ret'] is not None:
            Tr = arms[k + 1]['fire'] - 850
            hr = [j - len(p['pos_ret']) for j, x in enumerate(p['pos_ret']) if math.floor(K * (x - Tr)) == p['ret'][1]]
            rm_[hr[-1] if hr else None] += 1
            rows.append((k, p['ret'][1], Tr, p['pos_ret'], hr))
    return arms, pm, rm_, rows


if __name__ == '__main__':
    for i in [int(a) - 1 for a in sys.argv[1:]] or range(6):
        arms, pm, rm_, rows = fit(i)
        dirs = ''.join('A' if p['dir'] == 'AWAY' else 'H' for p in arms)
        print(f'burst {i+1}: {len(arms)} passes, dirs {dirs[:12]}..., print-move fit by read index {dict(pm)}, '
              f'return fit by read index (from the last) {dict(rm_)}')
        for r in rows:
            if not r[4]: print('   miss', r)
