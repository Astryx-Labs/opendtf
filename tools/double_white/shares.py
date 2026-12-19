#!/usr/bin/env python3
"""Per (head row, relative row): share of the row's inked pixels printed by each covering pass,
expressed against the covering nozzle q. Aggregates share-by-nozzle over all complete rows.

python3 shares.py B     -> prints mean share(q) per head-row class, and sum of shares per row
"""
import sys, os, collections
sys.path.insert(0, os.path.join(os.path.dirname(__file__), '..'))
import raster_model as rm
from cap008 import JOB, buffers
from passtab import passes
from decode import dots, window, place, VOFF
from geometry import base, covering


def collect(jobname):
    job = rm.parse_job(open(JOB, 'rb').read())
    Y0 = rm.first_row(job)
    mode = 'normal' if jobname == 'A' else 'double'
    ps, _, _ = passes(jobname); bufs = buffers(jobname)
    c = collections.Counter()           # (r, y, k) -> dots, plane 0 only
    for k, (p, (_, _, buf)) in enumerate(zip(ps, bufs)):
        X0, X1 = window(p)
        b = base(mode, k, Y0)
        for r, x, q, pl in place(dots(buf), p['dir'] == 'AWAY', X0, X1):
            if pl == 0:
                c[(r, b + 8 * q + VOFF[r], k)] += 1
    ink = {}
    for r in range(6):
        for y in range(job['rows']):
            row = job['px'][rm.ROW_CH[r]][y]
            ink[(r, y)] = 0 if row is None else sum(1 for v in row if v & 2)
    return job, Y0, mode, c, ink


if __name__ == '__main__':
    jn = sys.argv[1] if len(sys.argv) > 1 else 'B'
    job, Y0, mode, c, ink = collect(jn)
    for r in (0, 1, 3, 5):
        byq = collections.defaultdict(list); sums = collections.Counter(); ncov = collections.Counter()
        for y in range(Y0, job['rows']):
            if ink[(r, y)] < 2000: continue
            cov = covering(mode, r, y - Y0)
            s = 0
            for n, q in cov:
                f = c[(r, y, n)] / ink[(r, y)]
                byq[q].append(f); s += f
            sums[round(s, 2)] += 1; ncov[len(cov)] += 1
        print(f'head row {r}: covering-pass counts {dict(ncov)}; sum of shares per row {dict(sums.most_common(6))}')
        print('   q: mean share  ' + ' '.join(f'{q}:{sum(v)/len(v):.3f}' for q, v in sorted(byq.items())))
