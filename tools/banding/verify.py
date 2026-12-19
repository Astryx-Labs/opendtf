#!/usr/bin/env python3
"""Re-check every claim marked *proven* in BANDING.md. Ends with ALL PASS.

    OPENDTF_CAPTURES=... [OPENDTF_RUST=<worktree with fix/weave-mask>] PYTHONDONTWRITEBYTECODE=1 python3 verify.py

Needs captures 008 and 009. The checks of the new mask run when $OPENDTF_RUST (default: this repo) has the ignored
test `dump_job_passes` (branch fix/weave-mask); otherwise they are reported as skipped.
"""
import sys, os, subprocess, collections
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import dots as D  # noqa: E402
import compare as C  # noqa: E402
from vendor008 import vendor008a  # noqa: E402
import raster_model as rm  # noqa: E402

FAILS = []


def check(name, ok, detail=''):
    print(f'  [{"ok" if ok else "FAIL"}] {name}' + (f': {detail}' if detail else ''))
    if not ok: FAILS.append(name)


def inked(jb):
    return {(r, y, x): v for r in range(6) for y in range(jb['rows']) if jb['px'][rm.ROW_CH[r]][y]
            for x, v in enumerate(jb['px'][rm.ROW_CH[r]][y]) if v}


def exact_once(d, ink, label):
    check(f'{label}: every inked pixel printed exactly once, nothing off ink',
          d['n_of'].keys() == ink.keys() and d['bad'] == 0 and d['dup'] == 0,
          f'{len(d["n_of"])} dots, {len(ink)} inked, off-ink {d["bad"]}, twice {d["dup"]}')
    w, n, s = C.large_follows_dot(d)
    check(f'{label}: every large pixel gets its plane-1 bit, in the plane-0 pass (no drop-size feathering)',
          w == n == s, f'{w} / {n} / {s}')


def has_dump_test():
    repo = os.environ.get('OPENDTF_RUST', os.path.dirname(D.TOOLS))
    f = os.path.join(repo, 'crates/opendtf-protocol/src/weave.rs')
    return os.path.exists(f) and 'fn dump_job_passes' in open(f).read()


def main():
    jb = D.job(); ink = inked(jb)
    v3 = D.vendor(3); v2 = D.vendor(2)
    print('== 1. vendor decode (capture 009)')
    check('burst 3: 50 passes n = 0..49, STEP 40', [p[0] for p in v3['passes']] == list(range(50)) and v3['mode'] == 'normal')
    exact_once(v3, ink, 'burst 3')
    check('burst 2: 125 passes, STEP 16', len(v2['passes']) == 125 and v2['mode'] == 'double')
    exact_once(v2, ink, 'burst 2')

    print('== 2. the vendor mask is a fixed table keyed by (head row, y - Y0, x mod 544)')
    N = v3['n_of']; tot = eq = 0
    for (r, y, x), n in N.items():
        m = N.get((r, y, x + 544))
        if m is not None: tot += 1; eq += m == n
    check('burst 3: x and x + 544 always share the pass', eq == tot, f'{eq}/{tot}')
    a = vendor008a()
    m9 = {(r, y, x % 544): n for (r, y, x), n in N.items()}
    pairs = [(m9[(r, y, x % 544)], n) for (r, y, x), n in a['n_of'].items() if (r, y, x % 544) in m9]
    same = sum(1 for p, q in pairs if p == q)
    check('capture 008 A (other session, 5117-px job, Y0 144) = capture 009 burst 3 on every shared key',
          same == len(pairs) and len(pairs) > 5_000_000, f'{same}/{len(pairs)}')

    print('== 3. vendor shares: the linear ramp w(q)/51 per nozzle, no systematic deviation')
    for group in ((3, 5), (0, 1, 2, 4)):
        num = collections.Counter(); den = collections.Counter(); per = collections.defaultdict(collections.Counter)
        for (r, y, x), n in N.items():
            if r in group: per[(r, y)][n] += 1
        for (r, y), c in per.items():
            tot = sum(c.values())
            for n, q in D.G.covering('normal', r, y - v3['Y0']):
                num[q] += c[n]; den[q] += tot
        dev = max(abs(num[q] / den[q] - rm.weight(group[0], q) / 51) for q in den)
        check(f'head rows {group}: max |share(q) - w(q)/51|', dev < 0.012, f'{dev:.4f}')

    print('== 4. old OpenDTF lattice mask vs vendor (same job, Standard)')
    o = D.ours_old()
    exact_once(o, ink, 'old mask')
    m, ch, _ = C.match(v3, o)
    check('per-dot agreement equals the chance level of two independent masks', abs(m - ch) < 0.002, f'{m:.4f} vs {ch:.4f}')
    mean, mx = C.count_diff(v3, o)
    check('per-row per-pass shares agree (white rows)', mean < 0.012 and mx < 0.05, f'mean {mean:.4f} max {mx:.4f}')
    ev, eo = C.end_reliance(v3), C.end_reliance(o)
    dmax = max(abs(p - q) for p, q in zip(ev, eo))
    check('end-nozzle share per row class (yrel mod 40) agrees', dmax < 0.005, f'max diff {dmax:.4f}')

    print('== 5. the structural difference')
    cv = {k: C.corr(v3, *k) for k in ((0, 1), (8, 0), (1, 0), (3, 0), (5, 0), (7, 0))}
    co = {k: C.corr(o, *k) for k in ((0, 1), (8, 0))}
    check('vendor: next column and next nozzle of the same passes anti-correlated (~ -0.41)',
          -0.45 < cv[(0, 1)] < -0.37 and -0.45 < cv[(8, 0)] < -0.37, f'{cv[(0, 1)]:.3f} / {cv[(8, 0)]:.3f}')
    check('vendor: rows of other row classes uncorrelated',
          all(abs(cv[(k, 0)]) < 0.01 for k in (1, 3, 5, 7)), ' '.join(f'{cv[(k, 0)]:.3f}' for k in (1, 3, 5, 7)))
    check('old mask: next nozzle of the same passes independent', abs(co[(8, 0)]) < 0.03, f'{co[(8, 0)]:.3f}')
    tv, to = C.tonal(v3), C.tonal(o)
    check('tonal strength: vendor noise-like, old mask tonal', tv < 0.02 and to > 0.1, f'vendor {tv:.3f}, old {to:.3f}')

    print('== 6. new OpenDTF mask (branch fix/weave-mask)')
    if not has_dump_test():
        print('  [skip] $OPENDTF_RUST has no dump_job_passes test: point it at the fix/weave-mask worktree')
    else:
        for burst, vb, step in ((3, v3, 'standard'), (2, v2, 'fine')):
            nw = D.ours(step, tag='verify', fresh=True)
            exact_once(nw, ink, f'new mask, {step}')
            check(f'{step}: same pass numbers as the vendor', [p[0] for p in nw['passes']] == [p[0] for p in vb['passes']])
            m, ch, _ = C.match(vb, nw)
            check(f'{step}: per-dot agreement still at chance (a different realization)', abs(m - ch) < 0.005,
                  f'{m:.4f} vs {ch:.4f}')
            for k in ((0, 1), (8, 0)):
                a_, b_ = C.corr(vb, *k), C.corr(nw, *k)
                check(f'{step}: correlation at {k} within 0.05 of the vendor', abs(a_ - b_) < 0.05, f'{b_:.3f} vs {a_:.3f}')
            c1 = [C.corr(nw, k, 0) for k in (1, 3, 5, 7)]
            check(f'{step}: other row classes uncorrelated', all(abs(c) < 0.02 for c in c1), ' '.join(f'{c:.3f}' for c in c1))
            t = C.tonal(nw)
            check(f'{step}: tonal strength noise-like', t < 0.03, f'{t:.3f}')
    print('ALL PASS' if not FAILS else f'{len(FAILS)} FAILED: {FAILS}')
    return not FAILS


if __name__ == '__main__':
    sys.exit(0 if main() else 1)
