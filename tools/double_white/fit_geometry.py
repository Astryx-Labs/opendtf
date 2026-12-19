#!/usr/bin/env python3
"""Fit, per captured pass and per head row, the base row Yb such that every dot of that head row
(nozzle q -> image row y = Yb + 8q + VOFF[r]) lands on an inked layer-A pixel of the right plane.
No weave model is assumed: Yb is searched over all rows. Output: fit-<job>.json

python3 fit_geometry.py A B
"""
import sys, os, json, random
sys.path.insert(0, os.path.join(os.path.dirname(__file__), '..'))
import raster_model as rm
from cap008 import JOB, buffers
from passtab import passes
from decode import dots, window, place, VOFF

HERE = os.path.dirname(os.path.abspath(__file__))
OUT_DIR = os.environ.get('OPENDTF_FIT_DIR', os.path.join(os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__)))), '.cache', 'opendtf-tools'))


def ink(job, r, x, y, pl):
    if not (0 <= x < job['w'] and 0 <= y < job['rows']):
        return False
    row = job['px'][rm.ROW_CH[r]][y]
    return row is not None and (row[x] >> (1 - pl)) & 1 == 1


def fit_row(job, pts, r):
    """pts: [(x, q, pl)] of head row r -> list of Yb that fit all points."""
    rnd = random.Random(1)
    sample = rnd.sample(pts, min(200, len(pts)))
    hits = []
    for Yb in range(-1600, job['rows']):
        if all(ink(job, r, x, Yb + 8 * q + VOFF[r], pl) for x, q, pl in sample):
            if all(ink(job, r, x, Yb + 8 * q + VOFF[r], pl) for x, q, pl in pts):
                hits.append(Yb)
    return hits


def run(jobname):
    job = rm.parse_job(open(JOB, 'rb').read())
    ps, _, _ = passes(jobname)
    bufs = buffers(jobname)
    assert len(ps) == len(bufs), (len(ps), len(bufs))
    res = []
    for k, (p, (_, _, buf)) in enumerate(zip(ps, bufs)):
        assert len(buf) == p['W'] * 720, (k, len(buf), p['W'])
        X0, X1 = window(p)
        per = {}
        for r, x, q, pl in place(dots(buf), p['dir'] == 'AWAY', X0, X1):
            per.setdefault(r, []).append((x, q, pl))
        ent = dict(k=k, dir=p['dir'], X0=X0, X1=X1, W=p['W'], feed=p['feed'], rows={})
        for r, pts in sorted(per.items()):
            qs = [q for _, q, _ in pts]
            ent['rows'][r] = dict(n=len(pts), qmin=min(qs), qmax=max(qs), Yb=fit_row(job, pts, r))
        res.append(ent)
        print(k, p['dir'], X0, X1, {r: (v['n'], v['qmin'], v['qmax'], v['Yb'][:3]) for r, v in ent['rows'].items()}, flush=True)
    os.makedirs(OUT_DIR, exist_ok=True)
    json.dump(res, open(os.path.join(OUT_DIR, f'fit-{jobname}.json'), 'w'))


if __name__ == '__main__':
    for j in sys.argv[1:] or 'AB':
        run(j)
