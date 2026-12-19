#!/usr/bin/env python3
"""Cross-check the Rust weave encoder (crates/opendtf-protocol/src/weave.rs)
against tools/raster_model.py.

    cd tools && python3 weave_check/check.py

1. Runs the ignored Rust test `dump_for_python`, which writes test jobs
   (<name>.job, layer A) and their encoded passes (<name>.passes:
   per pass u32 n, x0, x1, feed, len, then len buffer bytes) to a temp dir.
2. Decodes every buffer with raster_model.decode_bits / _place and asserts:
   each dot is an inked pixel of the right channel and value bit; every inked
   pixel of every head row is placed exactly once; dots lie on the rows
   base(n, Y0) + 8q + VOFF[r] with q in the row's nozzle range and n one of
   the passes covering that row; directions/feeds follow PASS_SPEC.
3. Runs raster_model.model() (fallback hash mask, no pass cutoff, E = 15) on
   the same job bytes and compares pass counts and per-pass X0/X1/W.
"""
import os, struct, subprocess, sys, tempfile, time

TOOLS = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
REPO = os.path.dirname(TOOLS)
sys.path.insert(0, TOOLS)
sys.dont_write_bytecode = True  # tools/__pycache__ is tracked; do not touch it
import raster_model as rm  # noqa: E402

JOBS = ['k_square', 'cmyk_white', 'diagonal']
E = 15


def run_rust(out):
    env = dict(os.environ, WEAVE_DUMP_DIR=out)
    env.pop('RUSTUP_TOOLCHAIN', None)
    r = subprocess.run(['cargo', '+1.99.1', 'test', '--release', '-p', 'opendtf-protocol',
                        'dump_for_python', '--', '--ignored', '--nocapture'],
                       cwd=REPO, env=env, capture_output=True, text=True)
    if r.returncode:
        sys.exit(r.stdout + r.stderr)
    for line in r.stdout.splitlines():
        if 'passes' in line and 'px' in line:
            print('  rust:', line)


def read_passes(path):
    d = open(path, 'rb').read(); o = 0; out = []
    while o < len(d):
        n, x0, x1, feed, ln = struct.unpack_from('<5I', d, o); o += 20
        out.append((n, x0, x1, feed, d[o:o + ln])); o += ln
    return out


def feed_formula(ns):
    c = 286.65 * 25.4 / 1440
    R = [rm.base(n, 0) - rm.base(ns[0], 0) for n in ns]
    return [2 * (int(c * R[k + 1] / 2) - int(c * R[k] / 2)) for k in range(len(ns) - 1)] + [0]


def py_geometry(job, Y0):
    """Per-pass (X0, X1, W) of raster_model.model(): same assignment loop."""
    mask = rm.Mask(); xs = {}
    for r in range(6):
        for y in range(Y0, job['rows']):
            row = job['px'][rm.ROW_CH[r]][y]
            if row is None:
                continue
            cov = rm.covering(r, y - Y0)
            for x, v in enumerate(row):
                if v:
                    n = cov[mask.rank(r, y - Y0, x, cov)][0]
                    lo, hi = xs.get(n, (x, x))
                    xs[n] = (min(lo, x), max(hi, x))
    out = {}
    for n, (lo, hi) in xs.items():
        X0 = lo // 16 * 16
        X1 = min(-(-(hi + 1) // 16) * 16, job['w']) + E
        out[n] = (X0, X1, X1 - X0 + rm.SPAN + 1)
    return out


def check(name, d):
    jb = open(f'{d}/{name}.job', 'rb').read()
    job = rm.parse_job(jb)
    Y0 = rm.first_row(job)
    passes = read_passes(f'{d}/{name}.passes')
    t = time.time()
    placed = {}
    ndots = 0
    for n, x0, x1, feed, buf in passes:
        W = len(buf) // 720
        assert W == x1 - x0 + rm.SPAN + 1, (name, n)
        for r, x, y, q, pl in rm._place(rm.decode_bits(buf), n, x0, W, job, Y0):
            ndots += 1
            assert q in rm.qrange(r), (name, n, r, q)
            assert y == rm.base(n, Y0) + 8 * q + rm.VOFF[r]
            assert 0 <= x < job['w'] and Y0 <= y < job['rows'], (name, n, r, x, y)
            assert n in [c[0] for c in rm.covering(r, y - Y0)], (name, n, r, y)
            row = job['px'][rm.ROW_CH[r]][y]
            assert row is not None and (row[x] >> (1 - pl)) & 1, ('not inked', name, n, r, x, y, pl)
            k = (r, x, y)
            prev = placed.get(k)
            if prev is None:
                placed[k] = (n, 1 << (1 - pl))
            else:
                assert prev[0] == n, ('pixel split over passes', name, k, prev[0], n)
                assert not prev[1] & (1 << (1 - pl)), ('bit twice', name, k)
                placed[k] = (n, prev[1] | 1 << (1 - pl))
    inked = 0
    for r in range(6):
        for y in range(job['rows']):
            row = job['px'][rm.ROW_CH[r]][y]
            if row is None:
                continue
            for x, v in enumerate(row):
                if v:
                    inked += 1
                    got = placed.get((r, x, y))
                    assert got is not None and got[1] == v, ('missing/wrong', name, r, x, y, v, got)
    assert inked == len(placed), (name, inked, len(placed))
    ns = [p[0] for p in passes]
    assert ns == sorted(set(ns))
    assert [p[3] for p in passes] == feed_formula(ns), (name, 'feeds')
    dt = time.time() - t
    print(f'  {name:10s} Y0={Y0} passes={len(passes)} n={ns[0]}..{ns[-1]} dots={ndots} '
          f'inked pixels(per head row)={inked} placed exactly once: OK  feeds OK  ({dt:.1f} s)')

    # raster_model.model with its fallback hash mask (no cutoff), E = 15
    rm.n_passes = lambda *a: 1 << 30
    t = time.time()
    py = dict(rm.model(jb, rm.Mask(), E=E))
    geo_py = py_geometry(job, Y0)
    assert {n: g[2] for n, g in geo_py.items()} == {n: len(b) // 720 for n, b in py.items()}
    geo_rs = {p[0]: (p[1], p[2], len(p[4]) // 720) for p in passes}
    common = sorted(set(geo_py) & set(geo_rs))
    same = sum(geo_py[n] == geo_rs[n] for n in common)
    diff = [(n, geo_py[n], geo_rs[n]) for n in common if geo_py[n] != geo_rs[n]][:3]
    print(f'  {"":10s} python model(): passes={len(py)} (rust {len(passes)}); common n={len(common)}, '
          f'same X0/X1/W on {same}/{len(common)}; only-python n={sorted(set(geo_py) - set(geo_rs))} '
          f'only-rust n={sorted(set(geo_rs) - set(geo_py))} first diffs (n, py, rust)={diff} '
          f'({time.time() - t:.1f} s)')


def main():
    with tempfile.TemporaryDirectory() as d:
        print('rust dump ...')
        run_rust(d)
        print('checks:')
        for name in JOBS:
            check(name, d)
    print('ALL OK')


if __name__ == '__main__':
    main()
