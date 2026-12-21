#!/usr/bin/env python3
"""Capture 014: hold-to-move events (front-panel arrow keys, driven by the vendor driver).

  python3 holds.py          # key runs, X/tray moves, stops, film feeds, speeds

Everything is computed from the register traffic (cap014.py). Nothing here talks to USB.
"""
import itertools, statistics
import cap014 as c

K = 1.8829                       # X steps per encoder count (PASS_SPEC)
LO, HI = c.T('18:04:14'), c.T('18:04:36')


def key_runs(lo=LO, hi=HI):
    """[(code, t_first, t_last, n_reads, t_release)] consecutive non-idle 0x400D reads; t_release = first 0x60 after."""
    rs = c.reads(0x400D, lo, hi); out = []
    for i, (v, g) in enumerate(itertools.groupby(enumerate(rs), key=lambda x: x[1][1])):
        g = list(g)
        if v == 0x60: continue
        j = g[-1][0] + 1
        out.append((v, g[0][1][0], g[-1][1][0], len(g), rs[j][0] if j < len(rs) else None))
    return out


def _writes(lo, hi):
    return [(t, a, v) for t, k, a, v in c.window(lo, hi) if k == 'W']


def x_moves(lo=LO, hi=HI):
    """Every 0x400B start strobe (bit 0 set): dict(t, trig=(load, go, idle), tab, div, len, c0)."""
    sh = {}; out = []; w = _writes(lo, hi)
    for i, (t, a, v) in enumerate(w):
        if a == 0x400B and v & 1:
            prev = [x for x in w[max(0, i - 3):i] if x[1] == 0x400B][-1][2]
            nxt = next(x[2] for x in w[i + 1:] if x[1] == 0x400B)
            g = lambda b, n: sum(sh.get(b + k, 0) << (8 * k) for k in range(n))
            out.append(dict(t=t, trig=(prev, v, nxt), tab=g(0x4050, 2), div=g(0x405C, 4), len=g(0x4054, 4),
                            c0=sh.get(0x40C0)))
        sh[a] = v
    return out


def x_stops(lo=LO, hi=HI):
    """0x400B writes with bit 2 set that are not followed by a start strobe: [(t, [values...] in 0.5 s)]."""
    w = [(t, v) for t, a, v in _writes(lo, hi) if a == 0x400B]
    out = []; i = 0
    while i < len(w):
        t, v = w[i]
        if v & 4 and not (i + 1 < len(w) and w[i + 1][1] & 1 and w[i + 1][0] - t < 0.005):
            grp = [x for x in w[i - 1:] if x[0] - w[i - 1][0] < 0.5]
            out.append((w[i - 1][0], [x[1] for x in grp], [x[0] for x in grp]))
            i = w.index(grp[-1]) + 1
        else:
            i += 1
    return out


def feeds(lo=LO, hi=HI):
    """Film feed starts (W 40A4=01): dict(t, dir=40A1, tab, len, div)."""
    sh = {}; out = []
    for t, a, v in _writes(lo, hi):
        sh[a] = v
        if a == 0x40A4 and v == 1:
            g = lambda b, n: sum(sh.get(b + k, 0) << (8 * k) for k in range(n))
            out.append(dict(t=t, dir=sh[0x40A1], tab=g(0x4080, 2), len=g(0x4084, 4), div=g(0x408C, 4)))
    return out


def feed_stops(lo=LO, hi=HI):
    """W 40A4=04 followed by W 40A4=00 with no 01 between: [t]."""
    w = [(t, v) for t, a, v in _writes(lo, hi) if a == 0x40A4]
    return [t for (t, v), (t2, v2) in zip(w, w[1:]) if v == 4 and v2 == 0]


def first_after(addr, t0, pred, hi=HI):
    for t, v in c.reads(addr, t0, hi):
        if pred(v): return t, v
    return None, None


def pos_at(t0, which=0x417C):
    """Last complete u32 read at or before t0, and first one after."""
    r = c.u32_reads(which, LO, HI)
    before = [x for x in r if x[0] <= t0]; after = [x for x in r if x[0] > t0]
    return (before[-1] if before else None), (after[0] if after else None)


def speed(t0, t1, which=0x417C):
    """Rate (units/s) between the u32 samples taken strictly inside (t0, t1)."""
    r = [x for x in c.u32_reads(which, t0, t1)]
    (ta, pa), (tb, pb) = r[0], r[-1]
    return (pb - pa) / (tb - ta), r


if __name__ == '__main__':
    print('key runs (0x400D):')
    for v, a, b, n, rel in key_runs():
        print('  %02x  %s .. %s  %2d reads  release seen %s  held %.2f s' % (v, c.clk(a), c.clk(b), n, c.clk(rel), b - a))
    print('X / tray starts:')
    for m in x_moves():
        print('  %s trig %s tab %d div %d len %d 40c0=%s' % (c.clk(m['t']), '/'.join('%02x' % x for x in m['trig']),
              m['tab'], m['div'], m['len'], m['c0'] and '%02x' % m['c0']))
    print('X stop patterns:')
    for t, vs, ts in x_stops():
        print('  %s %s (last write +%.3f s)' % (c.clk(t), ' '.join('%02x' % x for x in vs), ts[-1] - ts[0]))
    print('film starts:')
    for f in feeds():
        print('  %s 40a1=%02x tab %d len %#x div %d' % (c.clk(f['t']), f['dir'], f['tab'], f['len'], f['div']))
    print('film stops:', ' '.join(c.clk(t) for t in feed_stops()))
    v, r = speed(c.T('18:04:19.0'), c.T('18:04:20.2'))
    print('X cruise away %.0f counts/s, samples %s' % (v, r))
    v, r = speed(c.T('18:04:22.0'), c.T('18:04:23.2'))
    print('X cruise home %.0f counts/s, samples %s' % (v, r))
