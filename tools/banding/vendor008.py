#!/usr/bin/env python3
"""Capture 008 A (normal white, STEP 40, a different session and a 5117-px job with the same Y0 = 144):
decode its per-dot pass assignment and compare it with capture 009 burst 3 at the same (head row, y, x mod 544).
If the vendor's mask is a fixed table, every shared key must agree."""
import sys, os, pickle, collections
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import dots as D  # noqa: E402  (sets sys.path for the tool modules)
import raster_model as rm  # noqa: E402
import geometry as G  # noqa: E402


def vendor008a():
    path = D.cache('banding-vendor-008A.pkl')
    if os.path.exists(path):
        return pickle.load(open(path, 'rb'))
    import cap008
    from passtab import passes
    from decode import dots, window, place
    job = rm.parse_job(open(cap008.JOB, 'rb').read()); Y0 = rm.first_row(job)
    ps, _, _ = passes('A'); bufs = cap008.buffers('A')
    n_of = {}; bad = 0
    for k, (p, (_, _, buf)) in enumerate(zip(ps, bufs)):
        X0, X1 = window(p); b = G.base('normal', k, Y0)
        for r, x, q, pl in place(dots(buf), p['dir'] == 'AWAY', X0, X1):
            y = b + 8 * q + rm.VOFF[r]
            row = job['px'][rm.ROW_CH[r]][y] if 0 <= y < job['rows'] else None
            if row is None or not 0 <= x < job['w'] or not (row[x] >> (1 - pl)) & 1:
                bad += 1; continue
            if pl == 0:
                n_of[(r, y, x)] = k
    out = dict(Y0=Y0, n_of=n_of, bad=bad, passes=len(ps))
    pickle.dump(out, open(path, 'wb'), protocol=4)
    return out


if __name__ == '__main__':
    a = vendor008a(); v = D.vendor(3)
    print(f'008 A: {a["passes"]} passes, Y0 {a["Y0"]}, {len(a["n_of"])} dots, off-ink {a["bad"]}')
    m9 = {(r, y, x % 544): n for (r, y, x), n in v['n_of'].items()}
    eq = tot = 0; per = collections.Counter(); pert = collections.Counter()
    for (r, y, x), n in a['n_of'].items():
        k = (r, y, x % 544)
        if k in m9:
            tot += 1; eq += m9[k] == n; pert[r] += 1; per[r] += m9[k] == n
    print(f'same (r, y, x mod 544) in both captures: {eq}/{tot} agree ' + ' '.join(f'r{r}:{per[r]}/{pert[r]}' for r in sorted(pert)))
