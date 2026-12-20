#!/usr/bin/env python3
"""Pass buffers of the capture-011 jobs, decoded to dots (reuses ../double_white/decode.py and ../raster_model.py).

stream(i)          -> the job's EP 0x01 bytes, in upload order
buffers(i)         -> [bytes] one buffer per armed pass (W x 720 bytes each, split by 0x4134)
dotsets(i)         -> [set((col, r, q'))] per pass
on_ink(i, off)     -> number of dots that do NOT land on an inked pixel of the layer-A job with row offsets `off`
python3 raster11.py      -> per-head-row column shift between the jobs
"""
import sys, os, collections
HERE = os.path.dirname(os.path.abspath(__file__))
for p in (HERE, os.path.join(HERE, '..'), os.path.join(HERE, '..', 'double_white')):
    sys.path.insert(0, p)
import raster_model as rm
from decode import dots
import cap011 as c, passtab11 as P

HIGH_OFF = [0, 64, 249, 498, 313, 562]          # K C M Wa Y Wb (raster_model.OFF, PASS_SPEC)
SLOW_OFF = [0, 65, 249, 499, 315, 564]          # Medium and Low (this capture)
D = [0, 4, 7, 1, 3, 5, 2, 6]


def stream(i):
    s, e = P.jobs()[i]
    return b''.join(c.payload(v) for t, k, a, v in c.all_ops() if k == 'D' and s - 1 <= t <= e)


def buffers(i):
    S = stream(i); arms = P.passes(i)[0]; off = 0; out = []
    for p in arms:
        n = p['W'] * 720; out.append(S[off:off + n]); off += n
    assert off == len(S)
    return out


def dotsets(i):
    return [set(dots(b)) for b in buffers(i)]


_JOB = None


def job():
    global _JOB
    if _JOB is None: _JOB = rm.parse_job(open(c.JOBS[0], 'rb').read())
    return _JOB


def on_ink(i, off, ds=None):
    """dots off ink (AWAY layout, STEP-40 weave base(n) = Y0 - 1404 + 40n + D[n%8])."""
    jb = job(); Y0 = rm.first_row(jb); px = jb['px']; bad = 0; arms = P.passes(i)[0]
    ds = ds or dotsets(i)
    for k, (p, st) in enumerate(zip(arms, ds)):
        X0 = p['fire'] - 2976; b = Y0 - 1404 + 40 * k + D[k % 8]
        for col, r, qq in st:
            q = qq % 180; x = col + X0 - off[r]; y = b + 8 * q + rm.VOFF[r]
            row = px[rm.ROW_CH[r]][y] if 0 <= y < jb['rows'] else None
            if q not in rm.qrange(r) or row is None or not 0 <= x < jb['w'] or not (row[x] >> (1 - qq // 180)) & 1:
                bad += 1
    return bad


def shift_ok(a, b, d):
    """True if every pass of b = the same pass of a with head row r moved by d[r] columns."""
    return all({(col + d[r], r, qq) for col, r, qq in x} == y for x, y in zip(a, b))


if __name__ == '__main__':
    A = dotsets(0); B = dotsets(1)
    for r in range(6):
        best = collections.Counter()
        for k in (5, 20, 30, 45):
            Hs = {(col, qq) for col, rr, qq in A[k] if rr == r}
            for dx in range(-5, 6):
                best[dx] += sum(1 for col, rr, qq in B[k] if rr == r and (col - dx, qq) in Hs)
        print('head row', r, 'Medium col - High col:', best.most_common(2))
