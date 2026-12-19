#!/usr/bin/env python3
"""Vendor (capture 009) vs OpenDTF: per-dot pass assignment on the identical job.

    python3 compare.py [--burst 3] [--ours old|new]
      old: the lattice mask of main up to 3453df0 (Python port in dots.py, checked equal to the Rust encoder)
      new: the Rust encoder in $OPENDTF_RUST (default this repo) through its ignored test `dump_job_passes`
           (branch fix/weave-mask: blue-noise tile); burst 2 is compared with the Fine step
Sections: geometry, per-dot match rate, per-row counts, neighbor statistics, correlation of the pass index between
nearby pixels, tonal strength of the per-row pass pattern, drop size by nozzle, end-nozzle reliance per row class.
"""
import sys, os, collections, math, argparse
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from dots import vendor, ours, ours_old, job, covers, rm, G  # noqa: E402

NAMES = 'K C M Wa Y Wb'.split()
WHITE = (3, 5)


def match(v, o):
    """(same-pass fraction, chance level for independent masks with the vendor's per-row shares, by head row)."""
    V, O = v['n_of'], o['n_of']
    assert V.keys() == O.keys()
    eq = sum(1 for k, n in V.items() if O[k] == n)
    cnt = per_row_counts(v); exp = 0.0
    for c in cnt.values():
        s = sum(c.values()); exp += sum(x * x for x in c.values()) / s
    by = collections.Counter(); tot = collections.Counter()
    for k, n in V.items():
        tot[k[0]] += 1; by[k[0]] += O[k] == n
    return eq / len(V), exp / len(V), {r: by[r] / tot[r] for r in tot}


def per_row_counts(d):
    c = collections.defaultdict(collections.Counter)
    for (r, y, x), n in d['n_of'].items():
        c[(r, y)][n] += 1
    return c


def count_diff(v, o):
    """Per-row, per-pass |vendor - ours| share on the solid white rows: (mean, max)."""
    cv, co = per_row_counts(v), per_row_counts(o); dev = []
    for k in cv:
        if k[0] not in WHITE: continue
        tot = sum(cv[k].values())
        dev += [abs(cv[k][n] - co[k][n]) / tot for n in cv[k]]
    return sum(dev) / len(dev), max(dev)


def same_pass(d, dy, dx, rows=WHITE):
    N = d['n_of']; same = tot = 0
    for (r, y, x), n in N.items():
        if r in rows:
            m = N.get((r, y + dy, x + dx))
            if m is not None:
                tot += 1; same += m == n
    return same / tot


def corr(d, dy, dx, r=3):
    """Correlation of the pass index n between (y, x) and (y + dy, x + dx), each row standardized."""
    N = d['n_of']; s = collections.defaultdict(float); s2 = collections.defaultdict(float); c = collections.Counter()
    for (rr, y, x), n in N.items():
        if rr == r: s[y] += n; s2[y] += n * n; c[y] += 1
    mu = {y: s[y] / c[y] for y in s}
    sd = {y: math.sqrt(max(s2[y] / c[y] - mu[y] ** 2, 1e-12)) for y in s}
    acc = 0.0; k = 0
    for (rr, y, x), n in N.items():
        if rr != r: continue
        m = N.get((r, y + dy, x + dx))
        if m is not None:
            acc += (n - mu[y]) / sd[y] * (m - mu[y + dy]) / sd[y + dy]; k += 1
    return acc / k


_TRIG = None


def tonal(d, r=3, every=4):
    """Mean over full white rows of: power of the strongest DFT line with period >= 4 px of the indicator
    'printed by the row's first covering pass' (x mod 544), as a fraction of the row's variance.
    About 0.012 for noise-like patterns; a lattice concentrates far more in single lines."""
    global _TRIG
    if _TRIG is None:
        _TRIG = [([math.cos(2 * math.pi * k * x / 544) for x in range(544)],
                  [math.sin(2 * math.pi * k * x / 544) for x in range(544)]) for k in range(1, 137)]
    N = d['n_of']; jb = job(); Y0 = d['Y0']; out = []
    for yr in range(0, jb['rows'] - Y0, every):
        y = Y0 + yr; ns = covers(d['mode'], r, yr)
        row = {}
        for x in range(jb['w']):
            n = N.get((r, y, x))
            if n is not None: row[x % 544] = n
        if len(row) < 544: continue
        s = [1.0 if row[x] == ns[0] else 0.0 for x in range(544)]
        m = sum(s) / 544; s = [a - m for a in s]; var = sum(a * a for a in s)
        if var == 0: continue
        best = 0.0
        for co, si in _TRIG:
            re = sum(a * b for a, b in zip(s, co)); im = sum(a * b for a, b in zip(s, si))
            best = max(best, 2 * (re * re + im * im) / 544)
        out.append(best / var)
    return sum(out) / len(out)


def large_follows_dot(d):
    """Every large pixel's plane-1 bit is printed, by the same pass as its plane-0 dot."""
    jb = job()
    want = sum(1 for (r, y, x) in d['n_of'] if jb['px'][rm.ROW_CH[r]][y][x] == 3)
    same = sum(1 for (r, y, x, n) in d['large'] if d['n_of'].get((r, y, x)) == n)
    return want, len(d['large']), same


def end_reliance(d):
    """Share of dots fired by the 10 outermost nozzles at either end of the range, per row class yrel mod 40."""
    tot = collections.Counter(); end = collections.Counter()
    for (r, y, x), n in d['n_of'].items():
        q = (y - G.base(d['mode'], n, d['Y0']) - rm.VOFF[r]) // 8 - rm.qrange(r)[0]
        cls = (y - d['Y0']) % 40
        tot[cls] += 1; end[cls] += q < 10 or q >= 80
    return [end[c] / tot[c] for c in range(40)]


def report(v, o, label):
    print(f'== vendor burst vs OpenDTF ({label})')
    print(f'  passes: vendor {len(v["passes"])}, ours {len(o["passes"]) or "(not encoded)"}')
    if o['passes']:
        diff = [(a, b) for a, b in zip(v['passes'], o['passes']) if a != b]
        print(f'  identical (n, direction, X0, X1): {len(v["passes"]) - len(diff)}/{len(v["passes"])} {diff}')
    m, ch, by = match(v, o)
    print(f'  same pass for the same dot: {m:.4f} (chance for independent masks with these shares {ch:.4f}); '
          + ' '.join(f'{NAMES[r]} {by[r]:.3f}' for r in sorted(by)))
    a, b = count_diff(v, o)
    print(f'  solid white rows, per-pass share |vendor - ours|: mean {a:.4f}, max {b:.4f}')
    offs = ((0, 1), (0, 2), (0, 3), (0, 4), (8, 0), (16, 0), (8, 1))
    print('  P(same pass) at (dy, dx), white rows:   ' + '  '.join(f'{o_}' for o_ in offs))
    for name, d in (('vendor', v), ('ours', o)):
        print(f'    {name:7s}' + ''.join(f'{same_pass(d, *o_):9.3f}' for o_ in offs))
    offs = ((0, 1), (0, 2), (8, 0), (16, 0)) + tuple((k, 0) for k in range(1, 8))
    print('  correlation of n at (dy, dx), Wa:       ' + ' '.join(f'{o_}' for o_ in offs))
    for name, d in (('vendor', v), ('ours', o)):
        print(f'    {name:7s}' + ''.join(f'{corr(d, *o_):8.3f}' for o_ in offs))
    print(f'  tonal strength (strongest line, period >= 4 px): vendor {tonal(v):.3f}, ours {tonal(o):.3f}')
    for name, d in (('vendor', v), ('ours', o)):
        w, n, s = large_follows_dot(d)
        print(f'  {name:7s} large pixels {w}, plane-1 bits {n}, with the plane-0 pass {s}')
    ev, eo = end_reliance(v), end_reliance(o)
    print(f'  end-nozzle share by row class (yrel mod 40): max |vendor - ours| {max(abs(a - b) for a, b in zip(ev, eo)):.4f}'
          f' (vendor range {min(ev):.3f}..{max(ev):.3f})')


if __name__ == '__main__':
    ap = argparse.ArgumentParser()
    ap.add_argument('--burst', type=int, default=3)
    ap.add_argument('--ours', choices=('old', 'new'), default='new')
    a = ap.parse_args()
    v = vendor(a.burst)
    step = 'fine' if v['mode'] == 'double' else 'standard'
    if a.ours == 'old':
        assert step == 'standard', 'the Python port covers the Standard step only'
        o = ours_old()
    else:
        o = ours(step, tag=os.environ.get('OPENDTF_TAG', 'new'), fresh=True)
    report(v, o, f'{a.ours} mask, {step} step')
