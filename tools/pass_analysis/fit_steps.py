#!/usr/bin/env python3
"""Least-squares fit of print-move steps:  steps = K * |T - p|,  T = window far edge +/- C
(or, at a width change, the next pass's near edge -/+ C).  p = candidate position source
read before the move.  Reports K, C and residuals for each candidate."""
import itertools, statistics as st
from ops import window
from sem import events
from passes import arms, WIN

def collect():
    out = []
    for k in WIN:
        ev = list(events(window(*WIN[k]))); ar = arms(k)
        last = {}; ai = -1; seen_arm = False
        for t, s in ev:
            if s.startswith('R POS'): last['pos_prev'] = last.get('pos'); last['pos'] = int(s.split('=')[1])
            if s.startswith('R R413C'): last['413c'] = int(s.split('=')[1])
            if s.startswith('W 410b=') and s[-2:] in ('01', '11'): ai += 1; last['pos_arm'] = last.get('pos'); seen_arm = True
            if s.startswith('XMOVE') and 'div=16058228' in s and seen_arm:
                seen_arm = False
                steps = int(s.split('len=')[1].split()[0]); away = 'AWAY' in s
                a = ar[ai]; nxt = ar[ai + 1] if ai + 1 < len(ar) else None
                if away: far = a['r4130'] + a['r4134']; nnear = nxt['r4130'] if nxt else None
                else: far = a['r4130'] - a['r4134']; nnear = nxt['r4130'] if nxt else None
                out.append(dict(job=k, away=away, steps=steps, far=far, nnear=nnear, **{x: last.get(x) for x in ('pos', 'pos_prev', '413c', 'pos_arm')}))
    return out

def target(r, C):
    if r['away']:
        T = r['far'] + C
        if r['nnear'] is not None: T = max(T, r['nnear'] + C)
    else:
        T = r['far'] - C
        if r['nnear'] is not None: T = min(T, r['nnear'] - C)
    return T

if __name__ == '__main__':
    R = collect()
    print(len(R), 'print moves')
    for src in ('pos', '413c', 'pos_arm', 'pos_prev'):
        best = None
        for K in [1.8829]:
            for C in range(830, 871):
                res = [r['steps'] - round(K * abs(target(r, C) - r[src])) for r in R if r[src] is not None]
                sc = sum(x * x for x in res)
                if best is None or sc < best[0]: best = (sc, K, C, res)
        sc, K, C, res = best
        print(f'{src:8s} K={K} C={C}: exact {sum(1 for x in res if x == 0)}/{len(res)}, |res|<=2: {sum(1 for x in res if abs(x) <= 2)}, max {max(map(abs, res))}')
    # the same per direction
    for away in (True, False):
        sub = [r for r in R if r['away'] == away]
        for C in (850,):
            res = [(r['job'], r['steps'] - round(1.8829 * abs(target(r, C) - r['pos']))) for r in sub]
            print('away' if away else 'home', C, sorted(collectionsCounter := {}) if False else '', [x for x in res if abs(x[1]) > 6][:12])
