#!/usr/bin/env python3
"""For every print move: intended target T = p0 +/- steps/K (p0 = in-flight latched position read
just before issue) and the commanded end E = cumulative steps/K since home (moves are queued and
executed in full). Both are compared with the fire window from 0x4130/0x4134."""
import json, statistics as st, collections
from motion_fit import moves
from passes import arms, WIN
K = 1.8829
rows = collections.defaultdict(list)
for k in WIN:
    mv = moves(k); ar = arms(k)
    seeks = [i for i, m in enumerate(mv) if m['steps'] > 10**8]
    S = 0; ai = 0
    for m in mv[seeks[-1] + 1:]:
        sg = 1 if m['dir'] == 'AWAY' else -1
        S += sg * m['steps']
        T = m['p0'] + sg * m['steps'] / K; E = S / K
        if m['div'] == 16058228 and ai < len(ar):           # print move (follows an arm)
            a = ar[ai]; ai += 1
            if sg > 0: lo, hi = a['r4130'], a['r4130'] + a['r4134']
            else: lo, hi = a['r4130'] - a['r4134'], a['r4130']
            end = hi if sg > 0 else lo
            rows[(k, m['dir'])].append((T - end if sg > 0 else end - T, E - end if sg > 0 else end - E, a['r4134']))
        elif m['tab'] == 1600:                                # positioning move before first pass
            a = ar[0]
            start = a['r4130']
            rows[(k, 'POSITION->' + ('AWAY' if a['base'] else 'HOME'))].append((T - start, E - start, a['r4134']))
for (k, d), v in rows.items():
    Tp = [x[0] for x in v]; Ep = [x[1] for x in v]
    print(f"{k:6s} {d:15s} n={len(v):2d}  intended overrun past window: mean {st.mean(Tp):6.1f} min {min(Tp):6.1f} max {max(Tp):6.1f} | "
          f"commanded overrun: mean {st.mean(Ep):6.1f} min {min(Ep):6.1f} max {max(Ep):6.1f}")
