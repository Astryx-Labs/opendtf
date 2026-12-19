#!/usr/bin/env python3
"""Clean-room model of the M1630 driver's layer-A job -> EP 0x01 pass buffers.

Derived only from USB capture 005 (+004 for determinism) and the layer-A jobs.
Pure Python, no dependencies.

    python3 tools/raster_model.py <capture-005.pcap>      # run the harness

Model summary (see REPORT in the docstrings below / PROTOCOL notes):

Geometry
  * head rows r (byte pair 2r,2r+1 in each 16-byte group):
        r: 0=K 1=C 2=M 3=W(a) 4=Y 5=W(b)
  * horizontal offset o[r] (columns, across carriage):  K 0, C 64, M 249,
    Y 313, Wa 498, Wb 562   (pairs K/C, M/Y, Wa/Wb are 64 apart)
  * vertical offset v[r] (1440-dpi rows): K 0, C +4, M 0, Y +4, Wa -8, Wb -4
  * nozzles q (0..179) at 8-row pitch; colour rows use q 90..179,
    white rows use q 0..89.

Weave (8-pass, 720x1440)
  * Y0 = first row containing any ink (leading empty rows cropped).
  * pass n (n = 0,1,2,...; empty passes are not sent but keep their n):
        base(n) = Y0 - 1404 + 40*n + D[n % 8],  D = [0,4,7,1,3,5,2,6]
    nozzle q of head row r prints image row  y = base(n) + 8*q + v[r]
  * a row is covered by 2-3 passes (n, n+8, n+16); feather weight of nozzle
        colour: w(q) = min(q-89, 40, 180-q)     white: w(q) = min(q+1, 40, 90-q)
    (weights of the covering nozzles always sum to 51).
  * which covering pass prints pixel (x,y) of head row r is a fixed mask
    M_r[(y-Y0), x mod 544] (period 544 in x, anchored at absolute x, relative y;
    different per head row; identical across repeated prints).  The mask itself
    is NOT derived: it is learned from captures (see learn_mask) and unknown
    entries fall back to a weighted hash (not byte exact).
  * passes n >= N are dropped (driver bug: t11 loses 6 rows):
        N = ceil((rows - Y0)/40) + 14 (+18 if the job contains white)

Pass buffer
  * n even ("forward"): col = x - X0 + o[r];  n odd: col = X1 - x + 562 - o[r]
  * X0 = floor16(min x printed in this pass)
    X1 = min(ceil16(max x printed + 1), width) + E     (E = 5 for the 360-px
    test jobs, 15 for the 2559-px strip: unexplained, see E_FOR_WIDTH)
  * width (columns) = X1 - X0 + 563, 720 bytes per column
  * bit for (col, r, q'): q' = q (plane 0, value bit 1) or q+180 (plane 1,
    value bit 0); s = q'>>3, b = (s+col)&1, g = s-b,
    byte = col*720 + 16*g + 2*r + b, mask = 1 << (q' & 7).
    (g = -1 for odd columns, s = 0: lands in the previous column's pad group.)
"""
import os
import struct, sys, time, hashlib

OFF = [0, 64, 249, 498, 313, 562]
VOFF = [0, 4, 0, -8, 4, -4]
ROW_CH = [0, 1, 2, 4, 3, 4]          # head row -> layer-A channel (K C M Y W)
COLOUR_ROWS = (0, 1, 2, 4)
D = [0, 4, 7, 1, 3, 5, 2, 6]
PERIOD = 544
SPAN = 562
# Right-edge lead-in E: only two data points, keyed by job width.
E_FOR_WIDTH = {360: 5, 2559: 15}
E_DEFAULT = 15


# ---------------------------------------------------------------- layer A
def parse_job(b):
    magic, dx, dy, rb, rows, w, wm, ch, bpp, npass, vsd, res = struct.unpack('<6If5I', b[:48])
    px = [[None] * rows for _ in range(ch)]
    o = 48
    for y in range(rows):
        for c in range(ch):
            row = b[o:o + rb]; o += rb
            if not any(row):
                px[c][y] = None
                continue
            v = bytearray(rb * 4)
            for k in range(4):
                sh = 6 - 2 * k
                v[k::4] = bytes((t >> sh) & 3 for t in row)
            px[c][y] = bytes(v[:w])
    return dict(rows=rows, w=w, ch=ch, rb=rb, px=px)


# ---------------------------------------------------------------- weave
def base(n, Y0):
    return Y0 - 1404 + 40 * n + D[n % 8]


def weight(r, q):
    if r in COLOUR_ROWS:
        return min(q - 89, 40, 180 - q)
    return min(q + 1, 40, 90 - q)


def qrange(r):
    return range(90, 180) if r in COLOUR_ROWS else range(0, 90)


_cov_cache = {}


def covering(r, yrel):
    """[(n, q, weight)] sorted by n for head row r and relative row yrel."""
    k = (r, yrel)
    if k in _cov_cache:
        return _cov_cache[k]
    lo, hi = qrange(r)[0], qrange(r)[-1]
    out = []
    n = 0
    while True:
        b = base(n, 0) + VOFF[r]
        if b + 8 * lo > yrel:
            break
        d = yrel - b
        if d % 8 == 0 and lo <= d // 8 <= hi:
            q = d // 8
            out.append((n, q, weight(r, q)))
        n += 1
    assert sum(t[2] for t in out) == 51, (r, yrel, out)
    _cov_cache[k] = out
    return out


def n_passes(rows, Y0, has_white):
    return -(-(rows - Y0) // 40) + 14 + (18 if has_white else 0)


# ---------------------------------------------------------------- mask
class Mask:
    """M_r[(yrel, x % 544)] -> rank (index into covering(r, yrel))."""

    def __init__(self):
        self.t = {}
        self.conflicts = 0
        self.misses = 0
        self.dropped = 0

    def add(self, r, yrel, x, rank):
        k = (r, yrel, x % PERIOD)
        old = self.t.get(k)
        if old is not None and old != rank:
            self.conflicts += 1
        self.t[k] = rank

    def rank(self, r, yrel, x, cov):
        k = (r, yrel, x % PERIOD)
        v = self.t.get(k)
        if v is not None:
            return v
        self.misses += 1
        h = int.from_bytes(hashlib.blake2s(repr(k).encode(), digest_size=4).digest(), 'little') % 51
        c = 0
        for i, (_, _, w) in enumerate(cov):
            c += w
            if h < c:
                return i
        return len(cov) - 1


# ---------------------------------------------------------------- encoder
def first_row(job):
    for y in range(job['rows']):
        if any(job['px'][c][y] for c in range(job['ch'])):
            return y
    return None


def model(job_bytes, mask=None, E=None, job=None):
    """layer-A job bytes -> list of (n, pass buffer bytes)."""
    job = job or parse_job(job_bytes)
    mask = mask or Mask()
    rows, w, px = job['rows'], job['w'], job['px']
    Y0 = first_row(job)
    if Y0 is None:
        return []
    has_white = any(px[4][y] for y in range(rows))
    N = n_passes(rows, Y0, has_white)
    if E is None:
        E = E_FOR_WIDTH.get(w, E_DEFAULT)
    passes = {}                       # n -> list of (r, x, q, v)
    for r in range(6):
        ch = ROW_CH[r]
        for y in range(Y0, rows):
            row = px[ch][y]
            if row is None:
                continue
            cov = covering(r, y - Y0)
            for x, v in enumerate(row):
                if not v:
                    continue
                n, q, _ = cov[mask.rank(r, y - Y0, x, cov)]
                if n >= N:
                    continue          # dropped by the driver
                passes.setdefault(n, []).append((r, x, q, v))
    out = []
    for n in sorted(passes):
        dots = passes[n]
        xmin = min(d[1] for d in dots); xmax = max(d[1] for d in dots)
        X0 = xmin // 16 * 16
        X1 = min(-(-(xmax + 1) // 16) * 16, w) + E
        W = X1 - X0 + SPAN + 1
        buf = bytearray(W * 720)
        for r, x, q, v in dots:
            col = x - X0 + OFF[r] if n % 2 == 0 else X1 - x + SPAN - OFF[r]
            for qq, on in ((q, v & 2), (q + 180, v & 1)):
                if not on:
                    continue
                s = qq >> 3
                b = (s + col) & 1
                buf[col * 720 + 16 * (s - b) + 2 * r + b] |= 1 << (qq & 7)
        out.append((n, bytes(buf)))
    return out


# ---------------------------------------------------------------- decoder / learner
def decode_bits(buf):
    """yield (col, r, q') for every set bit (inverse of the layout above)."""
    W = len(buf) // 720
    for i, v in enumerate(buf):
        if not v:
            continue
        col, k = divmod(i, 720)
        g, kk = divmod(k, 16)
        if kk >= 12:
            continue
        r, b = divmod(kk, 2)
        s = g + b
        if g == 44 and b == 1 and col % 2 == 0:   # odd column col+1, s = 0
            col += 1; s = 0
        for bit in range(8):
            if v >> bit & 1:
                yield col, r, 8 * s + bit


def _place(bits, n, X0, W, job, Y0):
    X1 = X0 + W - SPAN - 1
    for col, r, qq in bits:
        q = qq % 180
        x = col + X0 - OFF[r] if n % 2 == 0 else X1 - col + SPAN - OFF[r]
        y = base(n, Y0) + 8 * q + VOFF[r]
        yield r, x, y, q, qq // 180


def _fits(bits, n, X0, W, job, Y0):
    px = job['px']
    for r, x, y, q, pl in _place(bits, n, X0, W, job, Y0):
        if q not in qrange(r) or not (0 <= x < job['w'] and 0 <= y < job['rows']):
            return False
        row = px[ROW_CH[r]][y]
        if row is None or not (row[x] >> (1 - pl)) & 1:
            return False
    return True


def learn_mask(job, captured, mask):
    """Recover (n, X0) of each captured pass and record owner ranks in mask."""
    Y0 = first_row(job)
    prev = -1
    seen = set()
    for buf in captured:
        W = len(buf) // 720
        bits = list(decode_bits(buf))
        sample = bits[:: max(1, len(bits) // 300)]
        found = None
        for n in range(prev + 1, prev + 60):
            for X0 in range(0, job['w'] + 16, 16):
                if _fits(sample, n, X0, W, job, Y0) and _fits(bits, n, X0, W, job, Y0):
                    found = (n, X0); break
            if found:
                break
        if not found:
            return False
        n, X0 = found; prev = n
        for r, x, y, q, pl in _place(bits, n, X0, W, job, Y0):
            if pl:
                continue
            cov = covering(r, y - Y0)
            rank = [c[0] for c in cov].index(n)
            mask.add(r, y - Y0, x, rank)
            seen.add((r, y, x))
    # inked pixels never sent: the driver assigned them to a pass >= N
    N = n_passes(job['rows'], Y0, any(job['px'][4][y] for y in range(job['rows'])))
    for r in range(6):
        for y in range(Y0, job['rows']):
            row = job['px'][ROW_CH[r]][y]
            if row is None:
                continue
            cov = covering(r, y - Y0)
            late = [i for i, c in enumerate(cov) if c[0] >= N]
            for x, v in enumerate(row):
                if v and (r, y, x) not in seen and len(late) == 1:
                    mask.add(r, y - Y0, x, late[0])
                    mask.dropped += 1
    return True


# ---------------------------------------------------------------- capture
JOBS_005 = {'strip': ('13:18:14.9', '13:18:43.8'),
            't01': ('13:25:21.0', '13:25:29.8'), 't02': ('13:26:06.1', '13:26:15.0'), 't03': ('13:26:51.2', '13:27:00.2'),
            't04': ('13:27:36.3', '13:27:45.7'), 't05': ('13:28:23.8', '13:28:33.1'), 't06': ('13:29:09.9', '13:29:19.1'),
            't07': ('13:29:55.0', '13:30:04.5'), 't08': ('13:30:40.1', '13:30:48.5'), 't09': ('13:31:25.2', '13:31:33.7'),
            't10': ('13:32:10.3', '13:32:21.2'), 't11': ('13:32:55.4', '13:33:09.4'), 't12': ('13:33:40.5', '13:33:50.0'),
            't13': ('13:34:25.7', '13:34:34.3')}
REPO = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
JOB_FILES = {'strip': os.path.join(os.environ.get('OPENDTF_CAPTURES', 'captures-data'), 'job-20261218-113957.bin')}


def job_file(k):
    if k in JOB_FILES:
        return JOB_FILES[k]
    import glob
    return glob.glob(f'{REPO}/rip-out/tests/{k}-*.bin')[0]


def capture_passes(pcap):
    d = open(pcap, 'rb').read(); off = 24; ev = []
    while off + 16 <= len(d):
        sec, usec, incl, orig = struct.unpack('<IIII', d[off:off + 16]); p = d[off + 16:off + 16 + incl]; off += 16 + incl
        if len(p) < 27:
            continue
        hl = struct.unpack('<H', p[0:2])[0]
        if struct.unpack('<H', p[19:21])[0] != 4 or p[21] != 1 or p[16] & 1:
            continue
        if struct.unpack('<I', p[23:27])[0] == 0:
            continue
        ev.append((sec + usec / 1e6, bytes(p[hl:])))

    def T(s):
        return time.mktime(time.strptime('2026-12-18 ' + s[:8], '%Y-%m-%d %H:%M:%S')) + float('0' + s[8:])
    out = {}
    for k, (a, b) in JOBS_005.items():
        lo, hi = T(a) - 1.5, T(b) + 1.5
        res = []; cur = b''
        for t, u in ev:
            if lo <= t <= hi:
                cur += u
                if len(u) != 2097152:
                    res.append(cur); cur = b''
        out[k] = res
    return out


def harness(pcap):
    cap = capture_passes(pcap)
    jobs = {k: parse_job(open(job_file(k), 'rb').read()) for k in cap}
    print('learning masks ...', flush=True)
    per = {}
    for k in cap:
        m = Mask()
        ok = learn_mask(jobs[k], cap[k], m)
        per[k] = m
        print(f'  {k:6s} passes={len(cap[k]):3d} learn={"ok" if ok else "FAILED"} entries={len(m.t)} conflicts={m.conflicts} dropped-inferred={m.dropped}')
    for mode in ('leave-one-out', 'all-captures'):
        print(f'\n== mask source: {mode}')
        for k in cap:
            m = Mask()
            for k2, m2 in per.items():
                if mode == 'all-captures' or k2 != k:
                    for kk, v in m2.t.items():
                        if kk in m.t and m.t[kk] != v:
                            m.conflicts += 1
                        m.t[kk] = v
            got = model(None, m, job=jobs[k])
            want = cap[k]
            status = 'EXACT' if [g for _, g in got] == want else 'mismatch'
            msg = ''
            if status != 'EXACT':
                if len(got) != len(want):
                    msg = f'passes {len(got)} vs {len(want)}'
                for i, ((n, g), w_) in enumerate(zip(got, want)):
                    if g != w_:
                        if len(g) != len(w_):
                            msg += f' first diff: pass {i} (n={n}) width {len(g)//720} vs {len(w_)//720}'
                        else:
                            j = next(t for t in range(len(g)) if g[t] != w_[t])
                            nd = sum(1 for a, b in zip(g, w_) if a != b)
                            msg += f' first diff: pass {i} (n={n}) byte {j} (col {j//720}); {nd} bytes differ in pass'
                        break
            print(f'  {k:6s} {status:8s} mask-misses={m.misses:7d} merge-conflicts={m.conflicts} {msg}')


if __name__ == '__main__':
    harness(sys.argv[1] if len(sys.argv) > 1 else os.path.join(os.environ.get('OPENDTF_CAPTURES', 'captures-data'), '005/usb-005-20261218-131644.pcap'))
