#!/usr/bin/env python3
"""Per-pixel coverage of captured jobs A (normal) and B (double) under the fitted geometry
    base(n) = Y0 - LEAD + STEP*n + D[n%8],  STEP/LEAD = 40/1404 (normal), 16/1428 (double),  n = printed-pass index.
Counts, for every inked layer-A pixel and plane, how many dots each head row printed, and over which passes.

python3 coverage.py A B
"""
import sys, os, collections
sys.path.insert(0, os.path.join(os.path.dirname(__file__), '..'))
import raster_model as rm
from cap008 import JOB, buffers
from passtab import passes
from decode import dots, window, place, VOFF
from geometry import GEOM, base, covering

def run(jobname, verbose=True):
    job = rm.parse_job(open(JOB, 'rb').read())
    rows, w, px = job['rows'], job['w'], job['px']
    Y0 = rm.first_row(job)
    mode = 'normal' if jobname == 'A' else 'double'
    ps, _, _ = passes(jobname); bufs = buffers(jobname)
    # cnt[r][pl] : per-pixel number of dots of head row r, plane pl
    cnt = [[bytearray(rows * w) for _ in range(2)] for _ in range(6)]
    # which pass printed: store pass index+1 of first and second dot for plane 0
    who = [[bytearray(rows * w * 2) for _ in range(2)] for _ in range(6)]  # 16-bit little endian k+1
    off_ink = 0; total = 0; qbad = 0
    for k, (p, (_, _, buf)) in enumerate(zip(ps, bufs)):
        X0, X1 = window(p)
        b = base(mode, k, Y0)
        for r, x, q, pl in place(dots(buf), p['dir'] == 'AWAY', X0, X1):
            total += 1
            y = b + 8 * q + VOFF[r]
            if q not in rm.qrange(r):
                qbad += 1
            row = px[rm.ROW_CH[r]][y] if 0 <= y < rows else None
            if row is None or not (0 <= x < w) or not (row[x] >> (1 - pl)) & 1:
                off_ink += 1; continue
            i = y * w + x
            c = cnt[r][pl][i]
            if c < 2:
                who[r][c][2 * i] = (k + 1) & 255; who[r][c][2 * i + 1] = (k + 1) >> 8
            cnt[r][pl][i] = min(c + 1, 255)
    res = dict(total=total, off_ink=off_ink, qbad=qbad)
    if verbose:
        print(f'== {jobname} ({mode}): {len(ps)} passes, {total} dots, off-ink {off_ink}, nozzle-range violations {qbad}')
    # per-channel histograms
    hist = {}
    for r in range(6):
        ch = rm.ROW_CH[r]
        for pl in range(2):
            h = collections.Counter()
            for y in range(Y0, rows):
                row = px[ch][y]
                if row is None: continue
                base_i = y * w; cr = cnt[r][pl]
                for x, v in enumerate(row):
                    if (v >> (1 - pl)) & 1:
                        h[cr[base_i + x]] += 1
            if h:
                hist[(r, pl)] = dict(h)
                if verbose:
                    print(f'  head row {r} ({"K C M Wa Y Wb".split()[r]}) plane {pl}: prints-per-inked-pixel {dict(sorted(h.items()))}')
    res['hist'] = hist
    return res, cnt, who, job, Y0


if __name__ == '__main__':
    for j in sys.argv[1:] or 'AB':
        run(j)
