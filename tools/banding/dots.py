#!/usr/bin/env python3
"""Per-dot pass assignment, vendor vs OpenDTF, for the capture-009 job (KCMYRGW 10 mm patches).

Both sides are decoded from **pass buffers** with the same raster layout (tools/raster_model.py, double_white/decode.py):

  vendor(burst)    the EP 0x01 buffers of a capture-009 burst (default 3: feather 70 = STEP 40, Bi, normal white)
  ours(params)     OpenDTF's encoder (crates/opendtf-protocol, weave.rs) run on the identical 9100 job bytes through the
                   ignored Rust test `dump_job_passes` (worktree given by $OPENDTF_RUST, default: this repo)

Each returns dict(Y0, mode, n_of[(r, y, x)] = n (the pass whose plane-0 bit prints the dot), large = {(r, y, x, n)}
(plane-1 bits), passes = [(n, dir, X0, X1)], bad (dots off ink / outside the nozzle range), dup (pixels printed twice)).

Data comes from $OPENDTF_CAPTURES/009 (never hard-coded); results are cached in $OPENDTF_CACHE.
"""
import sys, os, pickle, struct, subprocess, collections
HERE = os.path.dirname(os.path.abspath(__file__))
TOOLS = os.path.dirname(HERE)
for d in ('', 'double_white', 'capture009', 'pass_analysis'):
    sys.path.insert(0, os.path.join(TOOLS, d))
sys.dont_write_bytecode = True
import raster_model as rm          # noqa: E402
import cap009                      # noqa: E402
import geometry as G               # noqa: E402
from decode import dots as buf_dots, place  # noqa: E402

GEOM = G.GEOM                      # 'normal' = STEP 40 / LEAD 1404, 'double' = STEP 16 / LEAD 1428
JOB = cap009.JOB
_JOB = None


def job():
    global _JOB
    if _JOB is None:
        _JOB = rm.parse_job(open(JOB, 'rb').read())
    return _JOB


def cache(name):
    os.makedirs(cap009.CACHE_DIR, exist_ok=True)
    return os.path.join(cap009.CACHE_DIR, name)


def _collect(bufs, mode, Y0):
    """bufs: [(n, away, X0, X1, bytes)] -> the dict described above."""
    jb = job(); n_of = {}; large = set(); bad = dup = 0; passes = []
    for n, away, X0, X1, buf in bufs:
        passes.append((n, 'AWAY' if away else 'HOME', X0, X1))
        b = G.base(mode, n, Y0)
        for r, x, q, pl in place(buf_dots(buf), away, X0, X1):
            y = b + 8 * q + rm.VOFF[r]
            row = jb['px'][rm.ROW_CH[r]][y] if 0 <= y < jb['rows'] else None
            if q not in rm.qrange(r) or row is None or not 0 <= x < jb['w'] or not (row[x] >> (1 - pl)) & 1:
                bad += 1; continue
            if pl == 0:
                if (r, y, x) in n_of: dup += 1
                n_of[(r, y, x)] = n
            else:
                large.add((r, y, x, n))
    return dict(Y0=Y0, mode=mode, n_of=n_of, large=large, passes=passes, bad=bad, dup=dup)


def vendor(burst=3):
    """Decode a capture-009 burst. Pass k of the burst is weave index n = k (every dot lands on ink with it)."""
    path = cache(f'banding-vendor-b{burst}.pkl')
    if os.path.exists(path):
        return pickle.load(open(path, 'rb'))
    from passtab9 import passes, jobs
    from decode import window
    ps, _, _ = passes(burst - 1)
    s, e = jobs()[burst - 1]
    bufs = cap009.buffers(s - 0.2, e + 0.2)
    mode = {50: 'normal', 125: 'double'}[len(ps)]
    Y0 = rm.first_row(job())
    out = _collect([(k, p['dir'] == 'AWAY') + window(p) + (buf,) for k, (p, (_, buf)) in enumerate(zip(ps, bufs))],
                   mode, Y0)
    pickle.dump(out, open(path, 'wb'), protocol=4)
    return out


def run_rust(out, step='standard', white='normal', direction='bi', job_path=None):
    repo = os.environ.get('OPENDTF_RUST', os.path.dirname(TOOLS))
    env = dict(os.environ, WEAVE_JOB=job_path or JOB, WEAVE_OUT=out, WEAVE_STEP=step, WEAVE_WHITE=white,
               WEAVE_DIRECTION=direction)
    env.pop('RUSTUP_TOOLCHAIN', None)
    r = subprocess.run(['cargo', '+1.99.1', 'test', '--release', '-p', 'opendtf-protocol', 'dump_job_passes',
                        '--', '--ignored', '--nocapture'], cwd=repo, env=env, capture_output=True, text=True)
    if r.returncode:
        sys.exit(r.stdout + r.stderr)


def read_passes(path):
    d = open(path, 'rb').read(); o = 0; out = []
    while o < len(d):
        n, x0, x1, dr, ln = struct.unpack_from('<5I', d, o); o += 20
        out.append((n, dr == 0, x0, x1, d[o:o + ln])); o += ln
    return out


def ours(step='standard', white='normal', direction='bi', tag=None, fresh=False):
    """Run OpenDTF's encoder on the capture-009 job and decode its buffers like the vendor's."""
    tag = tag or os.environ.get('OPENDTF_TAG', 'ours')
    path = cache(f'banding-{tag}-{step}-{white}-{direction}.pkl')
    if os.path.exists(path) and not fresh:
        return pickle.load(open(path, 'rb'))
    raw = cache(f'banding-{tag}-{step}-{white}-{direction}.passes')
    run_rust(raw, step, white, direction)
    mode = 'double' if (step == 'fine' or white == 'double') else 'normal'
    out = _collect(read_passes(raw), mode, rm.first_row(job()))
    pickle.dump(out, open(path, 'wb'), protocol=4)
    return out


def covers(mode, r, yrel):
    return [n for n, q in G.covering(mode, r, yrel)]


def summary(name, d):
    jb = job()
    inked = sum(1 for r in range(6) for y in range(jb['rows']) if jb['px'][rm.ROW_CH[r]][y]
                for v in jb['px'][rm.ROW_CH[r]][y] if v)
    print(f'{name}: {d["mode"]}, Y0 {d["Y0"]}, {len(d["passes"])} passes (n {d["passes"][0][0]}..{d["passes"][-1][0]}), '
          f'{len(d["n_of"])} dots / {inked} inked pixels, {len(d["large"])} large bits, off-ink {d["bad"]}, '
          f'printed twice {d["dup"]}')


if __name__ == '__main__':
    summary('vendor burst 3', vendor(3))
    summary('OpenDTF', ours())


# ------------------------------------------------------------------ the old OpenDTF mask, in Python
M64 = (1 << 64) - 1


def splitmix64(z):
    z = (z + 0x9E3779B97F4A7C15) & M64
    z = ((z ^ (z >> 30)) * 0xBF58476D1CE4E5B9) & M64
    z = ((z ^ (z >> 27)) * 0x94D049BB133111EB) & M64
    return z ^ (z >> 31)


def lattice_rank(r, yrel, x, ws_cov):
    """weave.rs `Feather` up to main 3453df0: u = (337·(x mod 544) + phase) mod 544, phase = splitmix64(key) mod 544,
    intervals [ceil(544·cum_k/51), ceil(544·cum_{k+1}/51)). ws_cov: list of weights in covering order."""
    key = ((r << 48) ^ (yrel & 0xFFFFFFFFFFFF) ^ 0x0D7F5EED) & M64
    u = ((x % 544) * 337 + splitmix64(key) % 544) % 544
    cum = 0
    for k, w in enumerate(ws_cov):
        cum += w
        if u < -(-544 * cum // 51):
            return k
    return len(ws_cov) - 1


def ours_old():
    """Standard step, normal white: the old lattice mask applied to the capture-009 job (no Rust needed)."""
    path = cache('banding-oldlattice.pkl')
    if os.path.exists(path):
        return pickle.load(open(path, 'rb'))
    jb = job(); Y0 = rm.first_row(jb); n_of = {}; large = set()
    for r in range(6):
        for y in range(Y0, jb['rows']):
            row = jb['px'][rm.ROW_CH[r]][y]
            if row is None:
                continue
            cov = G.covering('normal', r, y - Y0)
            ws = [rm.weight(r, q) for n, q in cov]
            for x, val in enumerate(row):
                if val:
                    n = cov[lattice_rank(r, y - Y0, x, ws)][0]
                    n_of[(r, y, x)] = n
                    if val & 1:
                        large.add((r, y, x, n))
    out = dict(Y0=Y0, mode='normal', n_of=n_of, large=large, passes=[], bad=0, dup=0)
    pickle.dump(out, open(path, 'wb'), protocol=4)
    return out
