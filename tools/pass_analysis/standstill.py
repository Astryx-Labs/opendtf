#!/usr/bin/env python3
"""Commanded position (sum of signed steps since the job's home seek / 1.8829) vs the latched
encoder position at standstill (before each parking move and at the end)."""
from motion_fit import moves
from passes import WIN
K = 1.8829
for k in WIN:
    mv = moves(k); seeks = [i for i, m in enumerate(mv) if m['steps'] > 10**8]
    S = 0; out = []
    for m in mv[seeks[-1] + 1:]:
        if m['tab'] in (850, 50): out.append((m['tab'], round(S / K, 1), m['p0']))
        S += (1 if m['dir'] == 'AWAY' else -1) * m['steps']
    out.append(('end', round(S / K, 1), mv[-1]['turn']))
    print(f'{k:6s}', '  '.join(f'[{t}] cmd={c} enc={e} diff={e - c:+.1f}' for t, c, e in out))
