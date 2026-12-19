#!/usr/bin/env python3
"""Y feed after each pass vs the weave: rows = base(n_next) - base(n), base(n) = 40n + D[n%8].
Tests cumulative rounding models  feed_k = q*(round(c*R_k/q) - round(c*R_{k-1}/q))."""
import json, math, os
D = [0, 4, 7, 1, 3, 5, 2, 6]
base = lambda n: 40 * n + D[n % 8]
J = json.load(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), 'passes.json')))
seqs = {}
for k, v in J.items():
    ns = [g['n'] for g in v['geom']]; feeds = [a.get('feed') for a in v['arms']]
    seqs[k] = (ns, feeds)
    tot_rows = base(ns[-1]) - base(ns[0]); tot = sum(f for f in feeds[:-1])
    print(f"{k:6s} passes={len(ns)} n={ns[:3]}..{ns[-1]} feeds={feeds[:8]}{'...' if len(feeds)>8 else ''} last={feeds[-1]} total={tot} rows={tot_rows} ratio={tot/tot_rows if tot_rows else 0:.5f}")
def test(c, q, mode):
    ok = tot = 0; bad = []
    for k, (ns, feeds) in seqs.items():
        R0 = base(ns[0])
        for i in range(len(ns) - 1):
            a = base(ns[i]) - R0; b = base(ns[i + 1]) - R0
            if mode == 'cum': pred = q * (round(c * b / q) - round(c * a / q))
            elif mode == 'cumfloor': pred = q * (math.floor(c * b / q) - math.floor(c * a / q))
            else: pred = q * round(c * (b - a) / q)
            tot += 1; ok += pred == feeds[i]
            if pred != feeds[i]: bad.append((k, ns[i], feeds[i], pred))
    return ok, tot, bad
if __name__ == '__main__':
    best = []
    for mode in ('cum', 'cumfloor', 'each'):
        for q in (1, 2):
            for i in range(0, 4001):
                c = 5.03 + i * 0.00001
                ok, tot, bad = test(c, q, mode)
                best.append((ok, -abs(c - 5.0505), mode, q, round(c, 5), tot, bad[:5]))
    best.sort(reverse=True)
    for b in best[:6]: print(b)
