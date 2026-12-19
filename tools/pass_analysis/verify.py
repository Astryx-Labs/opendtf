#!/usr/bin/env python3
"""Check every per-pass formula of PASS_SPEC.md against capture 005 (all 14 print jobs).
Run passes.py first (writes passes.json)."""
import json, math, os, collections
from fit_steps import collect, target
from motion_fit import moves
from passes import WIN
HERE = os.path.dirname(os.path.abspath(__file__))
J = json.load(open(os.path.join(HERE, 'passes.json')))
D = [0, 4, 7, 1, 3, 5, 2, 6]
base = lambda n: 40 * n + D[n % 8]
K = 1.8829; OVR = 850; CY = 286.65 * 25.4 / 1440
score = collections.Counter(); tot = collections.Counter()
def chk(name, ok): tot[name] += 1; score[name] += bool(ok)
for k, v in J.items():
    g, a = v['geom'], v['arms']
    n0 = g[0]['n']
    for i, (gg, aa) in enumerate(zip(g, a)):
        n, X0, X1, W = gg['n'], gg['X0'], gg['X1'], gg['W']
        away = n % 2 == 0
        chk('W = X1 - X0 + 563', W == X1 - X0 + 563)
        chk('0x4134 = W', aa['r4134'] == W)
        chk('0x4138 (read) = W - 1', aa['r4138'] == W - 1)
        chk('dir: n even -> 0x410B=0x10 + AWAY move; n odd -> 0x00 + HOME-WARD', (aa['base'] == 0x10) == away and (aa['move'] == 'AWAY') == away)
        chk('0x4130 = X0 + 2976 (away) | X1 + 3550 (home-ward)', aa['r4130'] == (X0 + 2976 if away else X1 + 3550))
        chk('print move profile tab=1600 div=16058228', aa['tab'] == 1600 and aa['div'] == 16058228)
        if i + 1 < len(g):
            R = lambda j: base(g[j]['n']) - base(n0)
            pred = 2 * (math.floor(CY * R(i + 1) / 2) - math.floor(CY * R(i) / 2))
            chk('feed = 2*(floor(c*R_next/2) - floor(c*R/2)), c = 286.65 steps/mm', aa['feed'] == pred)
        else:
            chk('feed after last pass = 0', aa['feed'] == 0)
R = collect()
for r in R:
    chk('print-move steps = floor(1.8829*|T - p|), T = far edge +/- 850 (or next near edge +/- 850)',
        r['steps'] == math.floor(K * abs(target(r, OVR) - r['pos_prev'])))
# positioning moves (slow profile 38519772) and parking
for k in WIN:
    mv = moves(k); ar = J[k]['arms']; ai = 0
    seeks = [i for i, m in enumerate(mv) if m['steps'] > 10**8]
    for m in mv[seeks[-1] + 1:]:
        if m['div'] == 38519772:
            # positioning before the pass about to be armed
            a = ar[min(ai, len(ar) - 1)]
            T = a['r4130'] - OVR if a['base'] else a['r4130'] + OVR
            chk('positioning steps = floor(1.8829*|T - p|), T = next near edge -/+ 850, p = last or previous latch',
                min(abs(m['steps'] - math.floor(K * abs(T - q))) for q in (m['p0'], m['p_prev']) if q is not None) == 0)
        elif m['div'] == 16058228: ai += 1
        elif m['tab'] == 850: chk('park fast: steps = floor(1.8829*(p - 142)) (+-1)', abs(m['steps'] - math.floor(K * (m['p0'] - 142))) <= 1)
        elif m['tab'] == 50: chk('park slow: steps = floor(1.8829*p) (+-1)', abs(m['steps'] - math.floor(K * m['p0'])) <= 1)
for name in tot: print(f'{score[name]:3d}/{tot[name]:3d}  {name}')
