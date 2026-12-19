#!/usr/bin/env python3
"""Cross-check the Rust weave in DOUBLE white ink volume against
tools/raster_model.py's buffer decoder (tools/double_white/DOUBLE_WHITE.md §4).

    cd tools && PYTHONDONTWRITEBYTECODE=1 python3 weave_check/check_double.py

1. Runs the ignored Rust test `dump_for_python` (see check.py), which also
   writes <name>.double.passes (WhiteVolume::Double) next to each <name>.job.
2. Decodes every buffer with raster_model.decode_bits / _place, with
   raster_model.base swapped for the double-mode base
   `Y0 − 1428 + 16·n + D[n % 8]`, and asserts:
   * each dot is an inked pixel of the right channel and value bit, with q in
     the head row's nozzle range and n one of the passes covering its row
     (covering found by brute force, independent of the Rust closed form);
   * colour (K C M Y) pixels are placed by exactly one pass;
   * white pixels are placed by exactly 2 distinct passes per white head row
     (Wa and Wb independently), each with the pixel's full value;
   * the large-drop bit (plane 1) is in the same pass as the plane-0 bit;
   * weights min(q−89 | q+1, 16, 180−q | 90−q) sum to 75 for every row;
   * directions follow n parity and feeds follow PASS_SPEC §5 with this base;
     the first feeds of an all-consecutive run match capture B's.
3. Compares pass counts with the normal-mode dump (≈ 2.5×).
"""
import os, sys, time

sys.dont_write_bytecode = True
HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import check  # noqa: E402  (also puts tools/ on sys.path)
import raster_model as rm  # noqa: E402

STEP, LEAD, WS = 16, 1444 - 16, 91 - 16
NORMAL_BASE = rm.base


def base_double(n, Y0):
    return Y0 - LEAD + STEP * n + rm.D[n % 8]


def weight(r, q):
    white = rm.ROW_CH[r] == 4
    return min(q + 1, STEP, 90 - q) if white else min(q - 89, STEP, 180 - q)


_cov_cache = {}


def covering(r, yrel):
    """[(n, q)] whose nozzle q of head row r lands on relative row yrel."""
    key = (r, yrel)
    if key not in _cov_cache:
        out = []
        for q in rm.qrange(r):
            # base_double(n, 0) = −LEAD + 16n + D[n % 8] must equal yrel − 8q − VOFF.
            t = yrel + LEAD - 8 * q - rm.VOFF[r]
            for j in range(8):
                rest = t - rm.D[j] - STEP * j
                if rest >= 0 and rest % (8 * STEP) == 0:
                    out.append((8 * (rest // (8 * STEP)) + j, q))
        _cov_cache[key] = sorted(out)
    return _cov_cache[key]


def feed_formula(ns):
    c = 286.65 * 25.4 / 1440
    R = [base_double(n, 0) - base_double(ns[0], 0) for n in ns]
    return [2 * (int(c * R[k + 1] // 2) - int(c * R[k] // 2)) for k in range(len(ns) - 1)] + [0]


def check_double(name, d):
    jb = open(f'{d}/{name}.job', 'rb').read()
    job = rm.parse_job(jb)
    Y0 = rm.first_row(job)
    passes = check.read_passes(f'{d}/{name}.double.passes')
    normal = check.read_passes(f'{d}/{name}.passes')
    t = time.time()
    placed = {}  # (r, x, y) -> {n: bits}
    ndots = 0
    rm.base = base_double
    try:
        for n, x0, x1, feed, buf in passes:
            W = len(buf) // 720
            assert W == x1 - x0 + rm.SPAN + 1, (name, n)
            for r, x, y, q, pl in rm._place(rm.decode_bits(buf), n, x0, W, job, Y0):
                ndots += 1
                assert q in rm.qrange(r), (name, n, r, q)
                assert y == base_double(n, Y0) + 8 * q + rm.VOFF[r]
                assert 0 <= x < job['w'] and Y0 <= y < job['rows'], (name, n, r, x, y)
                assert (n, q) in covering(r, y - Y0), (name, n, r, y)
                row = job['px'][rm.ROW_CH[r]][y]
                assert row is not None and (row[x] >> (1 - pl)) & 1, ('not inked', name, n, r, x, y, pl)
                per = placed.setdefault((r, x, y), {})
                bit = 1 << (1 - pl)
                assert not per.get(n, 0) & bit, ('bit twice in one pass', name, r, x, y, n)
                per[n] = per.get(n, 0) | bit
    finally:
        rm.base = NORMAL_BASE
    inked = 0
    hist = {}
    for r in range(6):
        white = rm.ROW_CH[r] == 4
        for y in range(job['rows']):
            row = job['px'][rm.ROW_CH[r]][y]
            if row is None:
                continue
            if y >= Y0:
                assert sum(weight(r, q) for _, q in covering(r, y - Y0)) == WS, (r, y)
            for x, v in enumerate(row):
                if not v:
                    continue
                inked += 1
                per = placed.get((r, x, y))
                assert per, ('missing', name, r, x, y)
                want = 2 if white else 1
                assert len(per) == want, ('count', name, r, x, y, per)
                # Every printing pass carries the full value: plane 1 follows plane 0.
                assert all(b == v for b in per.values()), ('value/plane split', name, r, x, y, v, per)
                hist[(white, len(per))] = hist.get((white, len(per)), 0) + 1
    assert inked == len(placed), (name, inked, len(placed))
    ns = [p[0] for p in passes]
    assert ns == sorted(set(ns))
    assert [p[3] for p in passes] == feed_formula(ns), (name, 'feeds')
    ratio = len(passes) / len(normal)
    assert 2.2 <= ratio <= 3.2, (name, ratio)
    print(f'  {name:10s} Y0={Y0} double passes={len(passes)} (normal {len(normal)}, x{ratio:.2f}) '
          f'n={ns[0]}..{ns[-1]} dots={ndots} pixels/head row={inked} '
          f'colour 1x={hist.get((False, 1), 0)} white 2x={hist.get((True, 2), 0)}: OK  '
          f'weights=75 OK  feeds OK  ({time.time() - t:.1f} s)')


def main():
    import tempfile
    # Golden values from capture 008 B (DOUBLE_WHITE.md §4.6).
    assert [base_double(k, 144) for k in range(4)] == [-1284, -1264, -1245, -1235]
    assert feed_formula(list(range(10))) == [100, 96, 50, 92, 90, 66, 102, 50, 102, 0]
    with tempfile.TemporaryDirectory() as d:
        print('rust dump ...')
        check.run_rust(d)
        print('checks (double white volume):')
        for name in check.JOBS:
            check_double(name, d)
    print('ALL OK')


if __name__ == '__main__':
    main()
