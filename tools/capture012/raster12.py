#!/usr/bin/env python3
"""Pass buffers of the capture-012 jobs (bidirectional), decoded to dots, placed per direction.

Reuses ../capture011/raster11.py (buffers, dotsets, the layer-A job) after cap012 has pointed cap011 at capture 012.

Placement (encoder framing; 1 count = 1 column):
  AWAY pass:      buffer column c fires at count fire + c;  image x = fire + c - 2976 - A[r]
  HOME-WARD pass: buffer column c fires at count fire - c;  image x = fire - c - K[r]
In the buffer framing that OpenDTF uses (raster_model / pass.rs), with 0x4130 = X1 + F_home:
  col = X1 - x + 562 - H[r]   <=>  K[r] = F_home - 562 + H[r]
so H (the home-ward row-offset table) = K - F_home + 562.

on_ink(i, A, K, ds)   -> dots that do NOT land on an inked pixel (STEP-40 weave, layer-A job)
fit_home(i, ds, ks)   -> per head row, the K that puts the most home-ward dots on ink (sampled passes)
python3 -I raster12.py   -> the fitted K and H for every speed
"""
import sys, os, collections
HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import cap012  # noqa: F401  (configures cap011 for capture 012)
import cap011 as c
import passtab11 as P
import raster11 as R
import raster_model as rm

D = R.D
HIGH_A = R.HIGH_OFF          # away row offsets at High   [0, 64, 249, 498, 313, 562]
SLOW_A = R.SLOW_OFF          # away row offsets at Medium/Low [0, 65, 249, 499, 315, 564]


def _ink(jb, Y0, k, r, qq, x):
    q = qq % 180; y = Y0 - 1404 + 40 * k + D[k % 8] + 8 * q + rm.VOFF[r]
    if q not in rm.qrange(r) or not 0 <= y < jb['rows'] or not 0 <= x < jb['w']: return False
    row = jb['px'][rm.ROW_CH[r]][y]
    return row is not None and bool((row[x] >> (1 - qq // 180)) & 1)


def on_ink(i, A, K, ds):
    """count of dots off ink; A = away row offsets, K = home-ward per-row constants."""
    jb = R.job(); Y0 = rm.first_row(jb); arms = P.passes(i)[0]; bad = 0
    for k, (p, st) in enumerate(zip(arms, ds)):
        f = p['fire']; away = p['dir'] == 'AWAY'
        for col, r, qq in st:
            x = col + f - 2976 - A[r] if away else f - col - K[r]
            if not _ink(jb, Y0, k, r, qq, x): bad += 1
    return bad


def fit_home(i, ds, ks=range(2950, 3600), sample=(5, 13, 21, 29, 37, 45)):
    """best K[r] per head row over sampled home-ward passes: {r: (K, hits, total)}."""
    jb = R.job(); Y0 = rm.first_row(jb); arms = P.passes(i)[0]
    hits = collections.defaultdict(collections.Counter); tot = collections.Counter()
    exp = {r: 2988 + rm.OFF[r] for r in range(6)}
    for k in sample:
        p = arms[k]; assert p['dir'] == 'HOME'
        f = p['fire']
        for col, r, qq in ds[k]:
            tot[r] += 1
            for d in range(-20, 21):
                if _ink(jb, Y0, k, r, qq, f - col - (exp[r] + d)): hits[r][exp[r] + d] += 1
    return {r: (hits[r].most_common(1)[0][0], hits[r].most_common(1)[0][1], tot[r]) for r in range(6)}


if __name__ == '__main__':
    for i in (0, 1):
        ds = R.dotsets(i); arms = P.passes(i)[0]
        fh = sorted({p['fire'] - p['W'] for p in arms if p['dir'] == 'HOME'})
        fit = fit_home(i, ds)
        print('job', i + 1, c.SPEEDS[i], 'home fire - W:', fh, 'fit K:', fit)
