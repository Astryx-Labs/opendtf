#!/usr/bin/env python3
"""Weave/feather analysis of the capture-009 jobs (all print the same layer-A job, tap-9100/conn-1.c2s.bin).

collect(i) -> per-burst dot bookkeeping:
   mode ('normal'/'double', from the pass count), Y0, ps (passtab9 arms), c[(r, y, k)] plane-0 dots per covering pass,
   ink[(r, y)] inked plane-0 pixels, bad (dots off ink / nozzle out of range), pixel sets per pass (optional)
python3 feather9.py 1 2 3      -> per-nozzle mean share for each burst, next to the model m*w(q)/(91-STEP)
"""
import sys, os, collections
HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.join(HERE, '..')); sys.path.insert(0, os.path.join(HERE, '..', 'double_white'))
import raster_model as rm
from cap009 import JOB, buffers
from passtab9 import passes, jobs
from decode import dots, window, place, VOFF
from geometry import base, covering, GEOM

_JOB = None


def job():
    global _JOB
    if _JOB is None:
        _JOB = rm.parse_job(open(JOB, 'rb').read())
    return _JOB


def mode_of(n_arms):
    return {50: 'normal', 125: 'double'}[n_arms]


def collect(i, keep_pixels=False):
    jb = job(); Y0 = rm.first_row(jb)
    ps, _, _ = passes(i)
    s, e = jobs()[i]
    bufs = buffers(s - 0.2, e + 0.2)
    mode = mode_of(len(ps))
    c = collections.Counter(); bad = 0; total = 0; pix = {}
    for k, (p, (_, buf)) in enumerate(zip(ps, bufs)):
        assert len(buf) == p['W'] * 720
        X0, X1 = window(p)
        b = base(mode, k, Y0)
        sset = set() if keep_pixels else None
        for r, x, q, pl in place(dots(buf), p['dir'] == 'AWAY', X0, X1):
            total += 1
            y = b + 8 * q + VOFF[r]
            row = jb['px'][rm.ROW_CH[r]][y] if 0 <= y < jb['rows'] else None
            if q not in rm.qrange(r) or row is None or not 0 <= x < jb['w'] or not (row[x] >> (1 - pl)) & 1:
                bad += 1; continue
            if pl == 0:
                c[(r, y, k)] += 1
            if sset is not None:
                sset.add((r, x, y, pl))
        if keep_pixels:
            pix[k] = sset
    ink = {}
    for r in range(6):
        for y in range(jb['rows']):
            row = jb['px'][rm.ROW_CH[r]][y]
            ink[(r, y)] = 0 if row is None else sum(1 for v in row if v & 2)
    return dict(mode=mode, Y0=Y0, ps=ps, bufs=bufs, c=c, ink=ink, bad=bad, total=total, pix=pix)


def model_w(mode, r, q):
    st = GEOM[mode]['step']
    return min(q + 1, st, 90 - q) if r in (3, 5) else min(q - 89, st, 180 - q)


def shares(d, r, min_ink=500):
    """mean share per covering nozzle q over all rows of head row r with >= min_ink inked pixels."""
    jb = job(); mode = d['mode']; byq = collections.defaultdict(list)
    for y in range(d['Y0'], jb['rows']):
        if d['ink'][(r, y)] < min_ink: continue
        for n, q in covering(mode, r, y - d['Y0']):
            byq[q].append(d['c'][(r, y, n)] / d['ink'][(r, y)])
    return {q: sum(v) / len(v) for q, v in byq.items()}


if __name__ == '__main__':
    for a in sys.argv[1:] or ['1', '2', '3']:
        i = int(a) - 1; d = collect(i)
        mode = d['mode']; ws = 91 - GEOM[mode]['step']
        print(f'== burst {a}: {mode}, {len(d["ps"])} passes, {d["total"]} dots, off-ink/out-of-range {d["bad"]}, Y0 {d["Y0"]}')
        for r in (0, 1, 2, 4, 3, 5):
            sh = shares(d, r)
            m = 2 if (mode == 'double' and r in (3, 5)) else 1
            dev = max(abs(v - m * model_w(mode, r, q) / ws) for q, v in sh.items()) if sh else None
            print(f'  row {r}: max |share - model| = {dev:.3f}' if sh else f'  row {r}: no rows')
            print('     ' + ' '.join(f'{q}:{v:.3f}' for q, v in sorted(sh.items())))
